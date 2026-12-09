//! The guest gives back the memory its file cache holds (ADR 0070). The guest's kernel keeps every
//! file it read or wrote in its page cache until it needs the memory, and a guest of a few GiB
//! rarely needs it, so the cache grows to the guest's size and holds that much of the host's
//! memory. The host already caches the same files. The agent therefore watches the cache and, when
//! it grows past [`CACHE_LIMIT_KIB`], drops it. The kernel reports free memory to the host, through
//! the balloon device, only in whole blocks of 2 MiB, and memory a program freed is scattered over
//! blocks still partly in use; so after a drop, and whenever the free memory grew by
//! [`FREED_KIB`] since the last look, the agent compacts the free memory into whole blocks.

/// How often the agent looks at the guest's memory.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// The file cache a guest may keep before the agent drops it, in KiB: 128 MiB.
pub const CACHE_LIMIT_KIB: u64 = 128 * 1024;

/// Growth of the free memory between two looks, in KiB, after which the agent compacts it: 64 MiB.
pub const FREED_KIB: u64 = 64 * 1024;

/// What the agent does after one look at the guest's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing changed that the host could take back.
    Nothing,
    /// A program freed memory: compact it, so it can be reported.
    Compact,
    /// The file cache is over its limit: drop it, then compact.
    DropAndCompact,
}

/// The step for a guest whose `/proc/meminfo` reads `meminfo`, when its free memory at the last
/// look was `free_before_kib`. Returns the step and the free memory now, for the next look. A text
/// without the lines it needs gives [`Step::Nothing`].
pub fn next_step(free_before_kib: u64, meminfo: &str) -> (Step, u64) {
    let free = field(meminfo, "MemFree").unwrap_or(free_before_kib);
    let step = if should_drop(meminfo) {
        Step::DropAndCompact
    } else if free >= free_before_kib.saturating_add(FREED_KIB) {
        Step::Compact
    } else {
        Step::Nothing
    };
    (step, free)
}

fn field(meminfo: &str, name: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix(name)?.strip_prefix(':')?;
        rest.trim().strip_suffix("kB")?.trim().parse().ok()
    })
}

/// The file cache the kernel could drop, in KiB, from the text of `/proc/meminfo`: its `Cached`
/// less `Shmem`, which holds the files of `/tmp` and other tmpfs mounts and cannot be dropped.
/// `None` when either line is missing or not a number.
pub fn droppable_cache_kib(meminfo: &str) -> Option<u64> {
    Some(field(meminfo, "Cached")?.saturating_sub(field(meminfo, "Shmem")?))
}

/// Whether a guest with this `/proc/meminfo` should drop its cache now.
pub fn should_drop(meminfo: &str) -> bool {
    droppable_cache_kib(meminfo).is_some_and(|kib| kib > CACHE_LIMIT_KIB)
}

/// Looks at the guest's memory every [`CHECK_EVERY`], for as long as the guest runs, and takes the
/// [`next_step`]. It drops file pages only (`1`), so the kernel keeps its folders and inodes, which
/// spare a share its slowest calls (ADR 0063). A failure is said once on standard error, and the
/// watch stops: the guest works as before, holding more of the host's memory.
#[cfg(target_os = "linux")]
pub fn watch() {
    let mut free = u64::MAX;
    loop {
        std::thread::sleep(CHECK_EVERY);
        let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") else {
            eprintln!("ampoule-agent: cannot read /proc/meminfo; the memory is kept");
            return;
        };
        let step;
        (step, free) = next_step(free, &meminfo);
        let done = match step {
            Step::Nothing => Ok(()),
            Step::Compact => std::fs::write("/proc/sys/vm/compact_memory", "1"),
            Step::DropAndCompact => std::fs::write("/proc/sys/vm/drop_caches", "1")
                .and_then(|()| std::fs::write("/proc/sys/vm/compact_memory", "1")),
        };
        if let Err(error) = done {
            eprintln!("ampoule-agent: cannot give the memory back ({error}); it is kept");
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEMINFO: &str = "MemTotal:        2032820 kB\nMemFree:         1990968 kB\nCached:           400000 kB\nSwapCached:            0 kB\nShmem:            100000 kB\n";

    #[test]
    fn the_droppable_cache_is_the_cache_less_the_tmpfs_files() {
        assert_eq!(droppable_cache_kib(MEMINFO), Some(300_000));
    }

    #[test]
    fn swap_cached_is_not_taken_for_cached() {
        let text = "SwapCached:   999999 kB\nCached:  10 kB\nShmem:  0 kB\n";
        assert_eq!(droppable_cache_kib(text), Some(10));
    }

    #[test]
    fn a_cache_over_the_limit_is_dropped_and_one_under_it_is_kept() {
        assert!(should_drop(MEMINFO));
        let small = MEMINFO.replace("400000", "200000");
        assert!(
            !should_drop(&small),
            "100 MB of droppable cache is under the limit"
        );
    }

    #[test]
    fn tmpfs_files_alone_never_cause_a_drop() {
        let text = "Cached: 900000 kB\nShmem: 900000 kB\n";
        assert!(!should_drop(text));
    }

    #[test]
    fn memory_a_program_freed_is_compacted_once() {
        let at = |free: u64| format!("MemFree: {free} kB\nCached: 1000 kB\nShmem: 0 kB\n");
        assert_eq!(
            next_step(u64::MAX, &at(100_000)),
            (Step::Nothing, 100_000),
            "the first look"
        );
        assert_eq!(
            next_step(100_000, &at(100_000 + FREED_KIB)),
            (Step::Compact, 100_000 + FREED_KIB)
        );
        assert_eq!(
            next_step(100_000 + FREED_KIB, &at(100_000 + FREED_KIB)).0,
            Step::Nothing
        );
        assert_eq!(
            next_step(100_000, &at(100_000 + FREED_KIB - 1)).0,
            Step::Nothing,
            "under the step"
        );
        assert_eq!(
            next_step(100_000, &at(50_000)).0,
            Step::Nothing,
            "memory taken, not freed"
        );
    }

    #[test]
    fn a_cache_over_the_limit_is_dropped_whatever_the_free_memory() {
        let text = format!("MemFree: 1 kB\n{MEMINFO}");
        assert_eq!(next_step(u64::MAX, &text).0, Step::DropAndCompact);
    }

    #[test]
    fn a_text_without_mem_free_keeps_the_last_figure() {
        assert_eq!(
            next_step(7, "Cached: 1 kB\nShmem: 0 kB\n"),
            (Step::Nothing, 7)
        );
    }

    #[test]
    fn a_meminfo_without_the_lines_drops_nothing() {
        for text in [
            "",
            "Cached: 900000 kB\n",
            "Shmem: 1 kB\n",
            "Cached: many kB\nShmem: 1 kB\n",
        ] {
            assert_eq!(droppable_cache_kib(text), None, "{text:?}");
            assert!(!should_drop(text));
        }
    }
}

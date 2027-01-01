//! What the host tells the runner, and how the runner answers. The runner is a program of its own,
//! so its command line, its exit codes and its answers are its interface (ADR nbn5).
//!
//! The host asks with the wire's requests (`Ping`, `Check`, `Run`) over the guest's Unix socket,
//! and with two of the runner's own ([`Asked`]): keep a command for clones, and run a clone. The
//! runner answers each in one frame of the wire's form: a kind byte, then the kind's fields. A run's
//! output comes first, in [`Answer::Output`] frames as the command writes it, then its end.
//!
//! A runner holds a world (`--root`), or one clone of a kept command (`--clone`), as its command
//! line says ([`RunnerLine`]).

use std::path::PathBuf;

use poet_proc::NotStarted;
use poet_sandbox::{Access, ClonePriority, Hide, Stream, World, OUTPUT_LIMIT};
#[cfg(unix)]
use poet_sandbox_wire::{
    read_frame, read_request, write_frame, write_request, Request, RunRequest,
};

/// The number of the runner's command line and answers. Any change that a runner built before it
/// would not accept raises it. The host sends it first, and a runner with another number refuses.
pub const PROTOCOL: u32 = 15;
/// The runner's command line was wrong.
pub const EXIT_USAGE: i32 = 2;
/// This system has no belljar platform: belljar runs on macOS on Apple silicon.
pub const EXIT_NO_PLATFORM: i32 = 3;
/// The runner could not make the world: the platform refused, or the image could not be packed.
pub const EXIT_FAILED: i32 = 4;
/// The host sent another [`PROTOCOL`]. The runner's standard error is then its own number, alone.
pub const EXIT_PROTOCOL: i32 = 5;
/// The running process lacks permission to use Hypervisor.framework.
pub const EXIT_ENTITLEMENT: i32 = 6;

/// The most bytes of one answer: both streams at their limit, and room for the rest.
pub const ANSWER_LIMIT: usize = 2 * OUTPUT_LIMIT + (64 << 10);

/// The most bytes of one [`Answer::Output`].
pub const OUTPUT_PIECE: usize = 64 << 10;

/// The most bytes of a clone's standard input.
pub const INPUT_LIMIT: usize = 16 << 20;

/// The first byte of the runner's own request to keep a command: the wire's tags are below it.
/// The requests travel over a Unix socket, so only there.
#[cfg(unix)]
const ASK_KEEP: u8 = 0x40;
/// The first byte of the runner's own request to run its clone.
#[cfg(unix)]
const ASK_CLONE: u8 = 0x41;
#[cfg(unix)]
const ASK_CHECKED_CLONE: u8 = 0x42;
#[cfg(unix)]
const ASK_WRITABLE_KEEP: u8 = 0x43;
#[cfg(unix)]
const ASK_WRITABLE_CLONE: u8 = 0x44;
#[cfg(unix)]
const CHECKED_LIMIT: usize = INPUT_LIMIT + 1 + std::mem::size_of::<[u64; 7]>();

/// A request a runner reads: one of the wire's, or one of its own.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// A request of the wire's form.
    Wire(Request),
    /// Run this command until it waits for its standard input, and keep the world there. Answered
    /// with [`Answer::Kept`], or with [`Answer::Ran`] when nothing was kept.
    Keep(RunRequest),
    /// Keep this command with a private layer.
    WritableKeep(RunRequest),
    /// Run the clone this runner holds, with these bytes as its standard input. Answered with
    /// [`Answer::Ran`].
    Clone(Vec<u8>),
    /// As [Asked::Clone], with the identity returned by the snapshot writer.
    CheckedClone([u64; 7], Vec<u8>),
    /// Resume a writable source into the clone runner's own scratch folder.
    WritableClone([u64; 7], Vec<u8>),
}

/// The payload of a wire request's frame.
#[cfg(unix)]
fn wire_payload(request: &Request) -> Result<Vec<u8>, poet_sandbox_wire::WireError> {
    let mut framed = vec![];
    write_request(&mut framed, request)?;
    Ok(framed.split_off(4))
}

/// Writes one request of the runner's own, as one frame.
#[cfg(unix)]
pub fn write_asked(
    to: &mut impl std::io::Write,
    asked: &Asked,
) -> Result<(), poet_sandbox_wire::WireError> {
    match asked {
        Asked::Wire(request) => write_request(to, request),
        Asked::Keep(run) | Asked::WritableKeep(run) => {
            let mut payload = vec![if matches!(asked, Asked::Keep(_)) {
                ASK_KEEP
            } else {
                ASK_WRITABLE_KEEP
            }];
            payload.extend(wire_payload(&Request::Run(run.clone()))?);
            write_frame(to, &payload, poet_sandbox_wire::MAX_FRAME)
        }
        Asked::Clone(input) => {
            let mut payload = vec![ASK_CLONE];
            payload.extend_from_slice(input);
            write_frame(to, &payload, INPUT_LIMIT + 1)
        }
        Asked::CheckedClone(words, input) | Asked::WritableClone(words, input) => {
            let mut payload = vec![if matches!(asked, Asked::CheckedClone(..)) {
                ASK_CHECKED_CLONE
            } else {
                ASK_WRITABLE_CLONE
            }];
            put_identity(&mut payload, words);
            payload.extend_from_slice(input);
            write_frame(to, &payload, CHECKED_LIMIT)
        }
    }
}

/// Reads one request, or `None` when the connection ended cleanly before one.
#[cfg(unix)]
pub fn read_asked(
    from: &mut impl std::io::Read,
) -> Result<Option<Asked>, poet_sandbox_wire::WireError> {
    use poet_sandbox_wire::WireError;
    let Some(payload) = read_frame(from, CHECKED_LIMIT)? else {
        return Ok(None);
    };
    // A wire request read back from its own frame, so its limits and its checks are the wire's.
    let wire = |payload: &[u8]| -> Result<Request, WireError> {
        if payload.len() > poet_sandbox_wire::MAX_FRAME {
            return Err(WireError::TooLarge {
                length: payload.len(),
            });
        }
        let mut framed = (payload.len() as u32).to_be_bytes().to_vec();
        framed.extend_from_slice(payload);
        read_request(&mut framed.as_slice())?.ok_or(WireError::Malformed)
    };
    match payload.first() {
        Some(&ASK_KEEP) | Some(&ASK_WRITABLE_KEEP) => match wire(&payload[1..])? {
            Request::Run(run) if payload[0] == ASK_WRITABLE_KEEP => {
                Ok(Some(Asked::WritableKeep(run)))
            }
            Request::Run(run) => Ok(Some(Asked::Keep(run))),
            _ => Err(WireError::Malformed),
        },
        Some(&ASK_CLONE) if payload.len() > INPUT_LIMIT + 1 => Err(WireError::TooLarge {
            length: payload.len(),
        }),
        Some(&ASK_CLONE) => Ok(Some(Asked::Clone(payload[1..].to_vec()))),
        Some(&ASK_CHECKED_CLONE) | Some(&ASK_WRITABLE_CLONE) => {
            let mut reader = Reader {
                bytes: &payload,
                at: 1,
            };
            let words = reader.identity().map_err(|_| WireError::Malformed)?;
            let input = payload[reader.at..].to_vec();
            Ok(Some(if payload[0] == ASK_WRITABLE_CLONE {
                Asked::WritableClone(words, input)
            } else {
                Asked::CheckedClone(words, input)
            }))
        }
        _ => Ok(Some(Asked::Wire(wire(&payload)?))),
    }
}

/// The protocol number a command line starts with, or `None` when it does not start with one.
pub fn protocol_of_line(words: &[String]) -> Option<u32> {
    match words {
        [flag, number, ..] if flag == "--protocol" => number.parse().ok(),
        _ => None,
    }
}

/// The number a runner prints on standard error when it exits with [`EXIT_PROTOCOL`], or `None`
/// when that is anything but a number.
pub fn protocol_of_runner(output: &[u8]) -> Option<u32> {
    std::str::from_utf8(output).ok()?.trim().parse().ok()
}

/// What `poet-sandbox-vm-runner --help` prints, built from the constants so it cannot drift.
pub fn help() -> String {
    format!(
        "poet-sandbox-vm-runner runs the commands of one poet-sandbox guest in poet-vm's process VM.\n\
         \n\
         Usage: poet-sandbox-vm-runner --protocol {PROTOCOL} --socket PATH --scratch DIR --root DIR\n\
         \x20                             [--root-image IMAGE] [--grant HOST GUEST ro|rw]... [--disk IMAGE GUEST]...\n\
         \x20                             [--overlay TARGET LOWER UPPER [--review PATTERN]... [--skip PATTERN]...\n\
         \x20                              [--skip-ignored] [--seed IMAGE PATH]...]\n\
         \x20                             [--memory-mib MIB] [--cpus N] [--read-ahead PATH]\n\
         \x20      poet-sandbox-vm-runner --protocol {PROTOCOL} --socket PATH --clone STATE --image IMAGE\n\
         \x20                             [--shared IMAGE]... [--priority normal|utility|background]\n\
         \x20                             [--read-ahead PATH]\n\
         \n\
         It packs the root folder, each grant at its guest path, and the contents of each disk's\n\
         carboy image IMAGE at its guest path, read-only, into one carboy image in DIR, whose files\n\
         stay in the disks' images, shared. With --root-image the root folder lies over that carboy\n\
         image, shared too, in overlayfs's form: its writes and removals go to the root folder.\n\
         then answers the host on the Unix socket PATH, a command at a time; a command it is asked to\n\
         keep is kept in DIR. With --overlay the world sees at TARGET the grant at LOWER under the\n\
         folder UPPER, a guest path under a read-write grant, and its changes there are written to\n\
         UPPER in overlayfs's form; the grants that hold LOWER and UPPER are not shown. Of LOWER\n\
         it hides skipped paths. --skip-ignored hides ignored paths outside review too.\n\
         Unless reviewed it also hides ignored tagged caches, __pycache__,\n\
         target beside Cargo.toml and .venv with pyvenv.cfg. With --seed it sees the contents of\n\
         the carboy image IMAGE, read-only, at PATH under TARGET, a relative path, its changes there\n\
         written to UPPER at PATH in overlayfs's form. A world uses at most MIB MiB of memory, and is told of at most N\n\
         processors. With --clone it runs one clone of the command kept in STATE, over the\n\
         carboy image IMAGE it was kept with, when the host sends its input, its processors at\n\
         --priority against other work (normal by default; background runs on what the machine has\n\
         spare). It must be signed with\n\
         the hypervisor entitlement on macOS.\n\
         \n\
         Exit codes: {EXIT_USAGE} the command line was wrong; {EXIT_NO_PLATFORM} this system has no belljar \
         platform;\n\
         {EXIT_FAILED} the world could not be made; {EXIT_PROTOCOL} another protocol (standard error is the \
         runner's number); {EXIT_ENTITLEMENT} missing com.apple.security.hypervisor entitlement.\n"
    )
}

/// A grant as the runner takes it: a host folder at a guest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantArg {
    /// The host folder.
    pub host: PathBuf,
    /// Its guest path.
    pub guest: String,
    /// Whether the guest's writes to it are refused.
    pub read_only: bool,
}

/// A layer's overlay as the runner takes it: three guest paths, each a grant's or under one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayArg {
    /// Where the world sees it.
    pub target: String,
    /// The guest path of the read-only folder under it.
    pub lower: String,
    /// The guest path of the folder its changes are written to.
    pub upper: String,
    /// What the world is not shown of the lower folder.
    pub hide: Hide,
    /// The seeds the world sees under the target.
    pub seeds: Vec<SeedArg>,
}

/// A seed as the runner takes it: a carboy image the world sees, read-only, at a path under the
/// overlay's target, its changes going to the upper folder at the same path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedArg {
    /// The carboy image on the host.
    pub image: PathBuf,
    /// Its path under the target, as [`poet_sandbox::is_seed_path`] accepts.
    pub path: String,
}

/// A disk as the runner takes it: a carboy image whose contents the world sees, read-only, at a
/// guest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskArg {
    /// The carboy image on the host.
    pub image: PathBuf,
    /// Its guest path.
    pub guest: String,
}

/// Which image file a caller-supplied cold read-ahead byte range addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadAheadTarget {
    /// The world's packed image (or a clone's `--image`).
    Image,
    /// The base image of an incremental refresh line, when present.
    Base,
    /// A shared image at zero-based index `n` (root image, then each disk, then each seed).
    Shared(u16),
}

impl ReadAheadTarget {
    /// Converts this target into `poet-vm-image`'s [`Holder`](poet_vm_image::Holder).
    pub fn holder(self) -> poet_vm_image::Holder {
        match self {
            ReadAheadTarget::Image => poet_vm_image::Holder::Image,
            ReadAheadTarget::Base => poet_vm_image::Holder::Base,
            ReadAheadTarget::Shared(index) => poet_vm_image::Holder::Shared(index),
        }
    }

    /// Converts a `poet-vm-image` [`Holder`](poet_vm_image::Holder) into a read-ahead target.
    pub fn from_holder(holder: poet_vm_image::Holder) -> ReadAheadTarget {
        match holder {
            poet_vm_image::Holder::Image => ReadAheadTarget::Image,
            poet_vm_image::Holder::Base => ReadAheadTarget::Base,
            poet_vm_image::Holder::Shared(index) => ReadAheadTarget::Shared(index),
        }
    }
}

/// Maximum gap between adjacent read-ahead extents that [`ReadAheadRange::coalesce`] merges.
///
/// Calibrated to merge intra-cluster gaps (`<= 64 KiB`) and amortize `F_RDADVISE` syscalls while
/// preserving separation across `>= 256 KiB` gaps so unused image regions are not prefetched.
pub const DEFAULT_READ_AHEAD_MAX_GAP_BYTES: u64 = 64 << 10;

/// Maximum concurrent cold-image read-ahead workers before NVMe queue contention degrades
/// co-executing GPU decode tail latency.
pub const DEFAULT_MAX_PARALLEL_READ_AHEAD: usize = 4;

/// One caller-supplied byte range `[offset, offset + len)` to prefetch once via file-descriptor
/// read-ahead (`F_RDADVISE`) when a cold runner starts, without retaining state in `poet-vm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadAheadRange {
    /// Which image file the range lies in.
    pub target: ReadAheadTarget,
    /// Byte offset inside that file.
    pub offset: u64,
    /// Length in bytes; zero-length ranges are ignored.
    pub len: u64,
}

impl ReadAheadRange {
    /// Builds a read-ahead range for `target`.
    pub const fn new(target: ReadAheadTarget, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target,
            offset,
            len,
        }
    }

    /// Builds a read-ahead range for shared image `index`.
    pub const fn shared(index: u16, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target: ReadAheadTarget::Shared(index),
            offset,
            len,
        }
    }

    /// Builds a read-ahead range from a `(Holder, offset, len)` tuple returned by
    /// `poet_vm_image::ReadSet::ranges`.
    pub fn from_holder(holder: poet_vm_image::Holder, offset: u64, len: u64) -> ReadAheadRange {
        ReadAheadRange {
            target: ReadAheadTarget::from_holder(holder),
            offset,
            len,
        }
    }

    /// Returns the `(Holder, offset, len)` tuple expected by `HvfPlatform::read_ahead_image`.
    pub fn into_holder_tuple(self) -> (poet_vm_image::Holder, u64, u64) {
        (self.target.holder(), self.offset, self.len)
    }

    /// Coalesces overlapping or nearby ranges per target when the gap between them is at most
    /// `max_gap_bytes`, dropping zero-length entries.
    ///
    /// Gaps strictly greater than `max_gap_bytes` remain separate so cold prefetch never bridges
    /// large unused regions between active clusters.
    pub fn coalesce(ranges: &[ReadAheadRange], max_gap_bytes: u64) -> Vec<ReadAheadRange> {
        let mut keyed: Vec<((u8, u16), ReadAheadTarget, u64, u64)> = ranges
            .iter()
            .filter(|r| r.len > 0)
            .map(|r| {
                let key = match r.target {
                    ReadAheadTarget::Image => (0u8, 0u16),
                    ReadAheadTarget::Base => (1u8, 0u16),
                    ReadAheadTarget::Shared(idx) => (2u8, idx),
                };
                (key, r.target, r.offset, r.offset.saturating_add(r.len))
            })
            .collect();
        keyed.sort_unstable_by_key(|&(key, _, start, end)| (key, start, end));

        let mut merged: Vec<ReadAheadRange> = Vec::with_capacity(keyed.len());
        for (_, target, start, end) in keyed {
            if let Some(last) = merged.last_mut() {
                if last.target == target {
                    let last_end = last.offset.saturating_add(last.len);
                    if start <= last_end.saturating_add(max_gap_bytes) {
                        let new_end = last_end.max(end);
                        last.len = new_end.saturating_sub(last.offset);
                        continue;
                    }
                }
            }
            merged.push(ReadAheadRange {
                target,
                offset: start,
                len: end.saturating_sub(start),
            });
        }
        merged
    }

    /// Computes the exact carboy v2 metadata prefix `[0, data_off)` for `path` by reading only its
    /// 256-byte header, without mapping or faulting the file body into the page cache.
    pub fn carboy_metadata(
        target: ReadAheadTarget,
        path: &std::path::Path,
    ) -> Result<ReadAheadRange, String> {
        use std::io::Read as _;
        let mut file = std::fs::File::open(path)
            .map_err(|error| format!("cannot open carboy image {}: {error}", path.display()))?;
        let file_len = file
            .metadata()
            .map_err(|error| format!("cannot stat carboy image {}: {error}", path.display()))?
            .len();
        let mut header = [0u8; 256];
        file.read_exact(&mut header).map_err(|error| {
            format!(
                "cannot read 256-byte carboy header from {}: {error}",
                path.display()
            )
        })?;
        if &header[0..8] != b"CARBOYIM" {
            return Err(format!(
                "{} is not a carboy image (invalid magic)",
                path.display()
            ));
        }
        let u32_at = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        let u64_at = |at: usize| {
            u64::from_le_bytes([
                header[at],
                header[at + 1],
                header[at + 2],
                header[at + 3],
                header[at + 4],
                header[at + 5],
                header[at + 6],
                header[at + 7],
            ])
        };
        let version = u32_at(8);
        if version != poet_vm_image::VERSION {
            return Err(format!(
                "unsupported carboy version {version} in {} (expected {})",
                path.display(),
                poet_vm_image::VERSION
            ));
        }
        let count = u64::from(u32_at(16));
        let numbers = u64::from(u32_at(20));
        let paths_len = u64_at(24);
        let slots = u64_at(32);
        let data_len = u64_at(40);
        let shared = u64::from(u32_at(136));
        if shared > poet_vm_image::MAX_SHARED as u64 {
            return Err(format!(
                "invalid shared image count {shared} in {}",
                path.display()
            ));
        }
        let layout = poet_vm_image::Layout::new(count, numbers, paths_len, slots, data_len, shared)
            .ok_or_else(|| format!("carboy header layout overflow in {}", path.display()))?;
        if file_len != layout.total {
            return Err(format!(
                "carboy image {} length {file_len} does not match header total {}",
                path.display(),
                layout.total
            ));
        }
        Ok(ReadAheadRange::new(target, 0, layout.data_off))
    }

    /// Builds a cold read-ahead plan for shared image `shared_index`: its exact carboy v2 metadata
    /// prefix plus `data_ranges`, coalesced across gaps of at most `max_gap_bytes`.
    pub fn for_cold_shared(
        shared_index: u16,
        image_path: &std::path::Path,
        data_ranges: &[ReadAheadRange],
        max_gap_bytes: u64,
    ) -> Result<Vec<ReadAheadRange>, String> {
        let meta =
            ReadAheadRange::carboy_metadata(ReadAheadTarget::Shared(shared_index), image_path)?;
        let mut combined = Vec::with_capacity(data_ranges.len() + 1);
        combined.push(meta);
        combined.extend_from_slice(data_ranges);
        Ok(ReadAheadRange::coalesce(&combined, max_gap_bytes))
    }
}

/// Writes `ranges` to `path` in the line-oriented format expected by `--read-ahead`.
pub fn write_read_ahead_file(
    path: &std::path::Path,
    ranges: &[ReadAheadRange],
) -> std::io::Result<()> {
    use std::fmt::Write as _;
    let mut text = String::new();
    for range in ranges {
        match range.target {
            ReadAheadTarget::Image => {
                let _ = writeln!(text, "image {} {}", range.offset, range.len);
            }
            ReadAheadTarget::Base => {
                let _ = writeln!(text, "base {} {}", range.offset, range.len);
            }
            ReadAheadTarget::Shared(index) => {
                let _ = writeln!(text, "shared:{index} {} {}", range.offset, range.len);
            }
        }
    }
    std::fs::write(path, text)
}

/// Reads `--read-ahead` byte ranges from `path`.
pub fn read_read_ahead_file(path: &std::path::Path) -> Result<Vec<ReadAheadRange>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut ranges = Vec::new();
    for (line_no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(kind) = parts.next() else {
            continue;
        };
        let (Some(off_s), Some(len_s), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!(
                "invalid read-ahead entry on line {}: expected `<target> <offset> <len>`",
                line_no + 1
            ));
        };
        let target = if kind == "image" {
            ReadAheadTarget::Image
        } else if kind == "base" {
            ReadAheadTarget::Base
        } else if let Some(rest) = kind.strip_prefix("shared:") {
            let index = rest.parse::<u16>().map_err(|_| {
                format!("invalid shared image index on line {}: {kind}", line_no + 1)
            })?;
            ReadAheadTarget::Shared(index)
        } else {
            return Err(format!(
                "unknown read-ahead target on line {}: {kind}",
                line_no + 1
            ));
        };
        let offset = off_s
            .parse::<u64>()
            .map_err(|_| format!("invalid read-ahead offset on line {}: {off_s}", line_no + 1))?;
        let len = len_s
            .parse::<u64>()
            .map_err(|_| format!("invalid read-ahead length on line {}: {len_s}", line_no + 1))?;
        ranges.push(ReadAheadRange {
            target,
            offset,
            len,
        });
    }
    Ok(ranges)
}

/// The runner's command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerArgs {
    /// Where it answers the host.
    pub socket: PathBuf,
    /// A folder of the guest's own, for the image and the layers.
    pub scratch: PathBuf,
    /// The world's root folder: the caller's clone, which the commands' writes outside the grants
    /// go to.
    pub root: PathBuf,
    /// The carboy image the root folder lies over, when the world's root is an image: the root
    /// folder is then its upper folder, in overlayfs's form.
    pub root_image: Option<PathBuf>,
    /// The grants.
    pub grants: Vec<GrantArg>,
    /// The disks.
    pub disks: Vec<DiskArg>,
    /// The relay's Unix socket, which the guest reaches at its proxy port.
    pub relay: Option<PathBuf>,
    /// The loopback port in the guest where the relay is reached.
    pub proxy_port: u16,
    /// The host ports the guest reaches at its loopback, each with its link's Unix socket.
    pub ports: Vec<(u16, PathBuf)>,
    /// The overlay of a layer, if the world has one.
    pub overlay: Option<OverlayArg>,
    /// The most memory the world may use, in MiB; the machine's when `None`.
    pub memory_mib: Option<u32>,
    /// The most processors the world is told of, 1 or more; belljar's count when `None`.
    pub cpus: Option<u8>,
    /// Optional path to a file of caller-supplied image byte ranges to prefetch once on cold start.
    pub read_ahead: Option<PathBuf>,
}

impl RunnerArgs {
    /// The command line for `world`, its socket and its scratch folder.
    pub fn for_world(world: &World, socket: PathBuf, scratch: PathBuf) -> RunnerArgs {
        RunnerArgs {
            socket,
            scratch,
            root: world.image.clone(),
            root_image: world.root_image.clone(),
            grants: world
                .grants
                .iter()
                .map(|grant| GrantArg {
                    host: grant.host.clone(),
                    guest: grant.guest.clone(),
                    read_only: grant.access == Access::ReadOnly,
                })
                .collect(),
            disks: world
                .disks
                .iter()
                .map(|disk| DiskArg {
                    image: disk.image.clone(),
                    guest: disk.guest.clone(),
                })
                .collect(),
            relay: world.relay.clone(),
            proxy_port: world.proxy_port,
            ports: world.ports.clone(),
            overlay: world.overlay.as_ref().map(|overlay| OverlayArg {
                target: overlay.target.clone(),
                lower: overlay.lower.clone(),
                upper: overlay.upper.clone(),
                hide: overlay.hide.clone(),
                seeds: overlay
                    .seeds
                    .iter()
                    .map(|seed| SeedArg {
                        image: seed.image.clone(),
                        path: seed.path.clone(),
                    })
                    .collect(),
            }),
            memory_mib: Some(world.memory_mib),
            cpus: Some(world.cpus),
            read_ahead: None,
        }
    }

    /// The shared images a world's image takes files from, in their order: the root image, then
    /// each disk's, then each seed's.
    pub fn shared_paths(&self) -> Vec<PathBuf> {
        self.root_image
            .iter()
            .chain(self.disks.iter().map(|disk| &disk.image))
            .chain(
                self.overlay
                    .iter()
                    .flat_map(|overlay| overlay.seeds.iter().map(|seed| &seed.image)),
            )
            .cloned()
            .collect()
    }

    /// The words of the command line, `--protocol` first.
    pub fn to_command_line(&self) -> Vec<std::ffi::OsString> {
        let mut words: Vec<std::ffi::OsString> = vec![
            "--protocol".into(),
            PROTOCOL.to_string().into(),
            "--socket".into(),
            self.socket.clone().into(),
            "--scratch".into(),
            self.scratch.clone().into(),
            "--root".into(),
            self.root.clone().into(),
        ];
        if let Some(image) = &self.root_image {
            words.push("--root-image".into());
            words.push(image.clone().into());
        }
        for grant in &self.grants {
            words.push("--grant".into());
            words.push(grant.host.clone().into());
            words.push(grant.guest.clone().into());
            words.push(if grant.read_only { "ro" } else { "rw" }.into());
        }
        for disk in &self.disks {
            words.push("--disk".into());
            words.push(disk.image.clone().into());
            words.push(disk.guest.clone().into());
        }
        if let Some(relay) = &self.relay {
            words.push("--relay".into());
            words.push(relay.clone().into());
        }
        words.push("--proxy-port".into());
        words.push(self.proxy_port.to_string().into());
        for (port, link) in &self.ports {
            words.push("--port".into());
            words.push(port.to_string().into());
            words.push(link.clone().into());
        }
        if let Some(overlay) = &self.overlay {
            words.push("--overlay".into());
            for path in [&overlay.target, &overlay.lower, &overlay.upper] {
                words.push(path.clone().into());
            }
            for pattern in &overlay.hide.review {
                words.push("--review".into());
                words.push(pattern.clone().into());
            }
            if overlay.hide.skip_ignored {
                words.push("--skip-ignored".into());
            }
            for pattern in &overlay.hide.skip {
                words.push("--skip".into());
                words.push(pattern.clone().into());
            }
            for seed in &overlay.seeds {
                words.push("--seed".into());
                words.push(seed.image.clone().into());
                words.push(seed.path.clone().into());
            }
        }
        if let Some(mib) = self.memory_mib {
            words.push("--memory-mib".into());
            words.push(mib.to_string().into());
        }
        if let Some(cpus) = self.cpus {
            words.push("--cpus".into());
            words.push(cpus.to_string().into());
        }
        if let Some(read_ahead) = &self.read_ahead {
            words.push("--read-ahead".into());
            words.push(read_ahead.clone().into());
        }
        words
    }

    /// Reads a command line, `--protocol` already taken off. Every flag but `--grant`, `--disk`
    /// and `--port` once.
    pub fn parse(words: &[std::ffi::OsString]) -> Result<RunnerArgs, String> {
        let (mut socket, mut scratch, mut root, mut relay) = (None, None, None, None);
        let mut root_image = None;
        let mut read_ahead = None;
        let mut proxy_port: Option<u16> = None;
        let (mut memory_mib, mut cpus): (Option<u32>, Option<u8>) = (None, None);
        let mut grants = vec![];
        let mut disks = vec![];
        let mut ports = vec![];
        let mut overlay: Option<OverlayArg> = None;
        let mut hide = Hide::default();
        let mut seeds: Vec<SeedArg> = vec![];
        let port_of = |v: std::ffi::OsString| {
            v.to_str()
                .and_then(|t| t.parse::<u16>().ok())
                .filter(|p| *p != 0)
                .ok_or_else(|| "a port is a number from 1 to 65535".to_string())
        };
        let mut at = 0;
        let value = |at: usize| {
            words
                .get(at)
                .cloned()
                .ok_or_else(|| "a flag without its value".to_string())
        };
        while at < words.len() {
            let flag = words[at].to_string_lossy().into_owned();
            let once = |slot: &mut Option<PathBuf>, v: std::ffi::OsString| {
                if slot.replace(PathBuf::from(v)).is_some() {
                    Err(format!("{flag} twice"))
                } else {
                    Ok(())
                }
            };
            match flag.as_str() {
                "--socket" => once(&mut socket, value(at + 1)?)?,
                "--scratch" => once(&mut scratch, value(at + 1)?)?,
                "--root" => once(&mut root, value(at + 1)?)?,
                "--root-image" => once(&mut root_image, value(at + 1)?)?,
                "--read-ahead" => once(&mut read_ahead, value(at + 1)?)?,
                "--relay" => once(&mut relay, value(at + 1)?)?,
                "--proxy-port" => {
                    if proxy_port.replace(port_of(value(at + 1)?)?).is_some() {
                        return Err("--proxy-port twice".to_string());
                    }
                }
                "--memory-mib" => {
                    let mib = value(at + 1)?
                        .to_str()
                        .and_then(|t| t.parse::<u32>().ok())
                        .filter(|m| *m != 0)
                        .ok_or("the memory is a number of MiB from 1")?;
                    if memory_mib.replace(mib).is_some() {
                        return Err("--memory-mib twice".to_string());
                    }
                }
                "--cpus" => {
                    let n = value(at + 1)?
                        .to_str()
                        .and_then(|t| t.parse::<u8>().ok())
                        .filter(|n| *n != 0)
                        .ok_or("the processors are a number from 1 to 255")?;
                    if cpus.replace(n).is_some() {
                        return Err("--cpus twice".to_string());
                    }
                }
                "--port" => {
                    ports.push((port_of(value(at + 1)?)?, PathBuf::from(value(at + 2)?)));
                    at += 1;
                }
                "--grant" => {
                    let access = value(at + 3)?;
                    let read_only = match access.to_str() {
                        Some("ro") => true,
                        Some("rw") => false,
                        _ => return Err("a grant's access is ro or rw".to_string()),
                    };
                    let guest = value(at + 2)?
                        .into_string()
                        .map_err(|_| "a guest path is text".to_string())?;
                    grants.push(GrantArg {
                        host: PathBuf::from(value(at + 1)?),
                        guest,
                        read_only,
                    });
                    at += 2;
                }
                "--overlay" => {
                    let path = |n: usize| {
                        value(at + n)?
                            .into_string()
                            .map_err(|_| "a guest path is text".to_string())
                    };
                    let given = OverlayArg {
                        target: path(1)?,
                        lower: path(2)?,
                        upper: path(3)?,
                        hide: Hide::default(),
                        seeds: vec![],
                    };
                    if overlay.replace(given).is_some() {
                        return Err("--overlay twice".to_string());
                    }
                    at += 2;
                }
                "--skip-ignored" => {
                    if hide.skip_ignored {
                        return Err("--skip-ignored twice".to_string());
                    }
                    hide.skip_ignored = true;
                    at += 1;
                    continue;
                }
                "--review" | "--skip" => {
                    let pattern = value(at + 1)?
                        .into_string()
                        .map_err(|_| "a pattern is text".to_string())?;
                    if flag == "--skip" {
                        hide.skip.push(pattern);
                    } else {
                        hide.review.push(pattern);
                    }
                }
                "--seed" => {
                    let path = value(at + 2)?
                        .into_string()
                        .ok()
                        .filter(|path| poet_sandbox::is_seed_path(path))
                        .ok_or("a seed's path is relative, without . or ..")?;
                    seeds.push(SeedArg {
                        image: PathBuf::from(value(at + 1)?),
                        path,
                    });
                    at += 1;
                }
                "--disk" => {
                    let guest = value(at + 2)?
                        .into_string()
                        .map_err(|_| "a guest path is text".to_string())?;
                    disks.push(DiskArg {
                        image: PathBuf::from(value(at + 1)?),
                        guest,
                    });
                    at += 1;
                }
                other => return Err(format!("unknown argument {other}")),
            }
            at += 2;
        }
        match overlay.as_mut() {
            Some(overlay) => {
                overlay.hide = hide;
                overlay.seeds = seeds;
            }
            None if hide == Hide::default() && seeds.is_empty() => {}
            None => {
                return Err("--review, --skip, --skip-ignored and --seed need --overlay".to_string())
            }
        }
        Ok(RunnerArgs {
            socket: socket.ok_or("no --socket")?,
            scratch: scratch.ok_or("no --scratch")?,
            root: root.ok_or("no --root")?,
            root_image,
            grants,
            disks,
            relay,
            proxy_port: proxy_port.unwrap_or(poet_sandbox::DEFAULT_PROXY_PORT),
            ports,
            overlay,
            memory_mib,
            cpus,
            read_ahead,
        })
    }
}

/// The command line of a runner that holds one clone of a kept command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneArgs {
    /// Where it answers the host.
    pub socket: PathBuf,
    /// The file of the kept world's state.
    pub state: PathBuf,
    /// The carboy image the world was kept with.
    pub image: PathBuf,
    /// Shared pack/root/seed images referenced by `image`, in its order.
    pub shared: Vec<PathBuf>,
    /// How the clone's processors stand against other work on the machine.
    pub priority: ClonePriority,
    /// Optional path to caller-supplied image byte ranges to prefetch once before clone runs.
    pub read_ahead: Option<PathBuf>,
}

impl CloneArgs {
    /// The words of the command line, `--protocol` first.
    pub fn to_command_line(&self) -> Vec<std::ffi::OsString> {
        let mut words: Vec<std::ffi::OsString> = vec![
            "--protocol".into(),
            PROTOCOL.to_string().into(),
            "--socket".into(),
            self.socket.clone().into(),
            "--clone".into(),
            self.state.clone().into(),
            "--image".into(),
            self.image.clone().into(),
            "--priority".into(),
            self.priority.as_str().into(),
        ];
        for path in &self.shared {
            words.push("--shared".into());
            words.push(path.clone().into());
        }
        if let Some(read_ahead) = &self.read_ahead {
            words.push("--read-ahead".into());
            words.push(read_ahead.clone().into());
        }
        words
    }
}

/// What a runner's command line asks it to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerLine {
    /// A world of a root folder and grants.
    World(Box<RunnerArgs>),
    /// One clone of a kept command.
    Clone(CloneArgs),
}

impl RunnerLine {
    /// Reads a command line, `--protocol` already taken off: a clone's when it has `--clone`.
    pub fn parse(words: &[std::ffi::OsString]) -> Result<RunnerLine, String> {
        if !words.iter().any(|word| word == "--clone") {
            return RunnerArgs::parse(words).map(|args| RunnerLine::World(Box::new(args)));
        }
        let (mut socket, mut state, mut image, mut read_ahead) = (None, None, None, None);
        let mut shared = Vec::new();
        let mut priority = None;
        let mut pairs = words.chunks(2);
        for pair in &mut pairs {
            let [flag, value] = pair else {
                return Err("a flag without its value".to_string());
            };
            if flag == "--shared" {
                shared.push(PathBuf::from(value));
                continue;
            }
            if flag == "--priority" {
                let named = value
                    .to_str()
                    .and_then(ClonePriority::from_name)
                    .ok_or_else(|| {
                        format!(
                            "--priority is normal, utility or background, not {}",
                            value.to_string_lossy()
                        )
                    })?;
                if priority.replace(named).is_some() {
                    return Err("--priority twice".to_string());
                }
                continue;
            }
            let slot = match flag.to_str() {
                Some("--socket") => &mut socket,
                Some("--clone") => &mut state,
                Some("--image") => &mut image,
                Some("--read-ahead") => &mut read_ahead,
                _ => return Err(format!("unknown argument {}", flag.to_string_lossy())),
            };
            if slot.replace(PathBuf::from(value)).is_some() {
                return Err(format!("{} twice", flag.to_string_lossy()));
            }
        }
        Ok(RunnerLine::Clone(CloneArgs {
            socket: socket.ok_or("no --socket")?,
            state: state.ok_or("no --clone")?,
            image: image.ok_or("no --image")?,
            shared,
            priority: priority.unwrap_or_default(),
            read_ahead,
        }))
    }
}

/// How a run ended, as the runner says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The program exited with this status.
    Code(i32),
    /// The program was not started, and nothing ran.
    NotStarted(NotStarted),
    /// The program made a system call belljar does not answer, by its number.
    UnknownCall(u64),
    /// The run failed for a reason of the platform or the host; the detail is for people.
    Failed(String),
    /// The command waited, but belljar cannot keep its world there, as with a busy sibling.
    KeepRefused,
    /// The world needed more memory than its ceiling, and was ended.
    OutOfMemory,
}

/// One answer of the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The answer to `Ping`: the world is made and the runner waits for commands.
    Pong,
    /// The answer to `Check`: the runner's build, and each place it packed into the world's image,
    /// as the start checks read a guest's mounts.
    Checked {
        /// The runner's build.
        build: String,
        /// Each grant's guest path, and whether the world's writes to it are refused.
        mounts: Vec<(String, bool)>,
    },
    /// A piece of a running command's output, as it wrote it on one stream: a run's output comes
    /// in these, before its [`Answer::Ran`]. At most [`OUTPUT_PIECE`] bytes.
    Output {
        /// The stream it was written on.
        stream: Stream,
        /// The bytes.
        data: Vec<u8>,
    },
    /// The answer to `Run`, after its output.
    Ran {
        /// How it ended.
        end: End,
        /// Its standard output, at most `OUTPUT_LIMIT` bytes: empty for a run, whose output came in
        /// [`Answer::Output`] frames.
        stdout: Vec<u8>,
        /// Its standard error, at most `OUTPUT_LIMIT` bytes.
        stderr: Vec<u8>,
        /// Whether either was cut at the limit.
        truncated: bool,
    },
    /// Before a run's `Ran`, when its world ran: the most memory the world held at once, in bytes,
    /// as belljar reports it, apart from the runner's own.
    Peak {
        /// The bytes.
        memory: u64,
    },
    /// The answer to a keep: the world is kept in the runner's scratch folder, as `kept-N.state`
    /// with the image it saw as `kept-N.img`.
    Kept {
        /// N, the number of the files.
        number: u32,
        /// The SHA-256 of the state's file.
        digest: [u8; 32],
        /// The snapshot writer's file identity, for the clone platform to compare.
        checked: [u64; 7],
        /// The bytes of the world's memory it keeps.
        memory: u64,
        /// What the command wrote before it waited, both streams together, at most
        /// `OUTPUT_LIMIT` bytes.
        output: Vec<u8>,
    },
}

/// The files of the world kept as `number` in a runner's scratch folder `scratch`: its state and
/// its image.
pub fn kept_files(scratch: &std::path::Path, number: u32) -> (PathBuf, PathBuf) {
    (
        scratch.join(format!("kept-{number}.state")),
        scratch.join(format!("kept-{number}.img")),
    )
}

/// Why an answer could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    /// The bytes are not an answer: an unknown kind, a field cut short, or bytes left over.
    Malformed,
}

const PONG: u8 = 0;
const RAN: u8 = 1;
const CHECKED: u8 = 2;
const KEPT: u8 = 3;
const OUTPUT: u8 = 4;
const PEAK: u8 = 5;
const STDOUT: u8 = 1;
const STDERR: u8 = 2;
const END_CODE: u8 = 0;
const END_NOT_STARTED: u8 = 1;
const END_UNKNOWN_CALL: u8 = 2;
const END_FAILED: u8 = 4;
const END_KEEP_REFUSED: u8 = 5;
const END_OUT_OF_MEMORY: u8 = 6;

fn put_identity(out: &mut Vec<u8>, words: &[u64; 7]) {
    for word in words {
        out.extend_from_slice(&word.to_be_bytes());
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn not_started_byte(reason: NotStarted) -> u8 {
    match reason {
        NotStarted::NotFound => 0,
        NotStarted::NotAllowed => 1,
        NotStarted::Other => 2,
    }
}

impl Answer {
    /// The answer's bytes, one frame's payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![];
        match self {
            Answer::Pong => out.push(PONG),
            Answer::Checked { build, mounts } => {
                out.push(CHECKED);
                put_bytes(&mut out, build.as_bytes());
                out.extend_from_slice(&(mounts.len() as u32).to_be_bytes());
                for (path, read_only) in mounts {
                    put_bytes(&mut out, path.as_bytes());
                    out.push(u8::from(*read_only));
                }
            }
            Answer::Output { stream, data } => {
                out.push(OUTPUT);
                out.push(match stream {
                    Stream::Stdout => STDOUT,
                    Stream::Stderr => STDERR,
                });
                put_bytes(&mut out, data);
            }
            Answer::Ran {
                end,
                stdout,
                stderr,
                truncated,
            } => {
                out.push(RAN);
                match end {
                    End::Code(code) => {
                        out.push(END_CODE);
                        out.extend_from_slice(&code.to_be_bytes());
                    }
                    End::NotStarted(reason) => {
                        out.push(END_NOT_STARTED);
                        out.push(not_started_byte(*reason));
                    }
                    End::UnknownCall(nr) => {
                        out.push(END_UNKNOWN_CALL);
                        out.extend_from_slice(&nr.to_be_bytes());
                    }
                    End::Failed(detail) => {
                        out.push(END_FAILED);
                        put_bytes(&mut out, detail.as_bytes());
                    }
                    End::KeepRefused => out.push(END_KEEP_REFUSED),
                    End::OutOfMemory => out.push(END_OUT_OF_MEMORY),
                }
                out.push(u8::from(*truncated));
                put_bytes(&mut out, stdout);
                put_bytes(&mut out, stderr);
            }
            Answer::Peak { memory } => {
                out.push(PEAK);
                out.extend_from_slice(&memory.to_be_bytes());
            }
            Answer::Kept {
                number,
                digest,
                checked,
                memory,
                output,
            } => {
                out.push(KEPT);
                out.extend_from_slice(&number.to_be_bytes());
                out.extend_from_slice(digest);
                put_identity(&mut out, checked);
                out.extend_from_slice(&memory.to_be_bytes());
                put_bytes(&mut out, output);
            }
        }
        out
    }

    /// Reads an answer from a frame's payload: every byte must belong to it.
    pub fn decode(bytes: &[u8]) -> Result<Answer, AnswerError> {
        let mut reader = Reader { bytes, at: 0 };
        let answer = match reader.byte()? {
            PONG => Answer::Pong,
            CHECKED => {
                let text = |bytes: &[u8]| {
                    String::from_utf8(bytes.to_vec()).map_err(|_| AnswerError::Malformed)
                };
                let build = text(reader.bytes()?)?;
                let count = u32::from_be_bytes(reader.array()?) as usize;
                // Each mount takes five bytes at least, so a count beyond the bytes left is refused
                // before anything is kept for it.
                if count > (bytes.len() - reader.at) / 5 {
                    return Err(AnswerError::Malformed);
                }
                let mut mounts = Vec::with_capacity(count);
                for _ in 0..count {
                    let path = text(reader.bytes()?)?;
                    let read_only = match reader.byte()? {
                        0 => false,
                        1 => true,
                        _ => return Err(AnswerError::Malformed),
                    };
                    mounts.push((path, read_only));
                }
                Answer::Checked { build, mounts }
            }
            RAN => {
                let end = match reader.byte()? {
                    END_CODE => End::Code(i32::from_be_bytes(reader.array()?)),
                    END_NOT_STARTED => End::NotStarted(match reader.byte()? {
                        0 => NotStarted::NotFound,
                        1 => NotStarted::NotAllowed,
                        2 => NotStarted::Other,
                        _ => return Err(AnswerError::Malformed),
                    }),
                    END_UNKNOWN_CALL => End::UnknownCall(u64::from_be_bytes(reader.array()?)),
                    END_FAILED => End::Failed(
                        String::from_utf8(reader.bytes()?.to_vec())
                            .map_err(|_| AnswerError::Malformed)?,
                    ),
                    END_KEEP_REFUSED => End::KeepRefused,
                    END_OUT_OF_MEMORY => End::OutOfMemory,
                    _ => return Err(AnswerError::Malformed),
                };
                let truncated = match reader.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(AnswerError::Malformed),
                };
                let stdout = reader.bytes()?.to_vec();
                let stderr = reader.bytes()?.to_vec();
                if stdout.len() > OUTPUT_LIMIT || stderr.len() > OUTPUT_LIMIT {
                    return Err(AnswerError::Malformed);
                }
                Answer::Ran {
                    end,
                    stdout,
                    stderr,
                    truncated,
                }
            }
            OUTPUT => {
                let stream = match reader.byte()? {
                    STDOUT => Stream::Stdout,
                    STDERR => Stream::Stderr,
                    _ => return Err(AnswerError::Malformed),
                };
                let data = reader.bytes()?.to_vec();
                if data.len() > OUTPUT_PIECE {
                    return Err(AnswerError::Malformed);
                }
                Answer::Output { stream, data }
            }
            PEAK => Answer::Peak {
                memory: u64::from_be_bytes(reader.array()?),
            },
            KEPT => {
                let number = u32::from_be_bytes(reader.array()?);
                let digest = reader.array()?;
                let checked = reader.identity()?;
                let memory = u64::from_be_bytes(reader.array()?);
                let output = reader.bytes()?.to_vec();
                if output.len() > OUTPUT_LIMIT {
                    return Err(AnswerError::Malformed);
                }
                Answer::Kept {
                    number,
                    digest,
                    checked,
                    memory,
                    output,
                }
            }
            _ => return Err(AnswerError::Malformed),
        };
        if reader.at != bytes.len() {
            return Err(AnswerError::Malformed);
        }
        Ok(answer)
    }
}

struct Reader<'b> {
    bytes: &'b [u8],
    at: usize,
}

impl<'b> Reader<'b> {
    fn identity(&mut self) -> Result<[u64; 7], AnswerError> {
        let mut words = [0; 7];
        for word in &mut words {
            *word = u64::from_be_bytes(self.array()?);
        }
        Ok(words)
    }

    fn take(&mut self, n: usize) -> Result<&'b [u8], AnswerError> {
        let end = self.at.checked_add(n).ok_or(AnswerError::Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(AnswerError::Malformed)?;
        self.at = end;
        Ok(taken)
    }
    fn byte(&mut self) -> Result<u8, AnswerError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AnswerError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn bytes(&mut self) -> Result<&'b [u8], AnswerError> {
        let len = u32::from_be_bytes(self.array()?) as usize;
        self.take(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn a_command_line_reads_back_as_it_was_made() {
        let args = RunnerArgs {
            socket: "/tmp/a.sock".into(),
            scratch: "/tmp/s".into(),
            root: "/tmp/root".into(),
            root_image: Some("/packs/userland.img".into()),
            grants: vec![
                GrantArg {
                    host: "/p".into(),
                    guest: "/work".into(),
                    read_only: false,
                },
                GrantArg {
                    host: "/v".into(),
                    guest: "/vendor".into(),
                    read_only: true,
                },
            ],
            disks: vec![DiskArg {
                image: "/packs/rust.img".into(),
                guest: "/toolchains/rust".into(),
            }],
            relay: None,
            proxy_port: 27631,
            ports: vec![],
            overlay: Some(OverlayArg {
                target: "/work".into(),
                lower: "/.ampoule/lower".into(),
                upper: "/.ampoule/layer/upper".into(),
                hide: Hide {
                    review: vec!["target".into()],
                    skip: vec!["repos/".into(), "a b".into()],
                    skip_ignored: true,
                },
                seeds: vec![
                    SeedArg {
                        image: "/seeds/a.img".into(),
                        path: "target".into(),
                    },
                    SeedArg {
                        image: "/seeds/b c.img".into(),
                        path: "web/node_modules".into(),
                    },
                ],
            }),
            memory_mib: Some(2048),
            cpus: Some(4),
            read_ahead: Some("/tmp/read-ahead.txt".into()),
        };
        let words = args.to_command_line();
        let text: Vec<String> = words
            .iter()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(protocol_of_line(&text), Some(PROTOCOL));
        assert_eq!(RunnerArgs::parse(&words[2..]), Ok(args));
    }

    #[test]
    fn a_wrong_command_line_says_what_is_wrong() {
        let parse = |words: &[&str]| {
            RunnerArgs::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(parse(&["--socket", "s", "--scratch", "d"])
            .unwrap_err()
            .contains("--root"));
        assert!(parse(&["--root", "r", "--root", "r"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--grant", "/h", "/g", "rx"])
            .unwrap_err()
            .contains("ro or rw"));
        assert!(parse(&["--memory-mib", "0"]).unwrap_err().contains("MiB"));
        assert!(parse(&["--cpus", "0"]).unwrap_err().contains("processors"));
        assert!(parse(&["--cpus", "1", "--cpus", "2"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--overlay", "/w", "/l"])
            .unwrap_err()
            .contains("value"));
        assert!(
            parse(&["--overlay", "/w", "/l", "/u", "--overlay", "/w", "/l", "/u"])
                .unwrap_err()
                .contains("twice")
        );
        assert!(parse(&["--skip", "x"]).unwrap_err().contains("--overlay"));
        assert!(parse(&["--skip-ignored"])
            .unwrap_err()
            .contains("--overlay"));
        assert!(parse(&["--skip-ignored", "--skip-ignored"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--seed", "/i", "target"])
            .unwrap_err()
            .contains("--overlay"));
        for bad in ["/etc", "../x", "a/../b", "", "a//b", "a/."] {
            assert!(
                parse(&["--overlay", "/w", "/l", "/u", "--seed", "/i", bad])
                    .unwrap_err()
                    .contains("seed"),
                "{bad}"
            );
        }
        assert!(parse(&["--other"]).unwrap_err().contains("unknown"));
        assert!(parse(&["--socket"]).unwrap_err().contains("value"));
    }

    #[test]
    fn a_worlds_relay_and_ports_read_back_and_a_bad_port_is_refused() {
        let args = RunnerArgs {
            socket: "/tmp/a.sock".into(),
            scratch: "/tmp/s".into(),
            root: "/tmp/r".into(),
            root_image: None,
            grants: vec![],
            disks: vec![],
            relay: Some("/tmp/relay.sock".into()),
            proxy_port: 3128,
            ports: vec![
                (8080, "/tmp/p8080.sock".into()),
                (9000, "/tmp/p9000.sock".into()),
            ],
            overlay: None,
            memory_mib: None,
            cpus: None,
            read_ahead: None,
        };
        let words = args.to_command_line();
        assert_eq!(
            RunnerLine::parse(&words[2..]),
            Ok(RunnerLine::World(Box::new(args)))
        );
        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        let base = ["--socket", "a", "--scratch", "s", "--root", "r"];
        let with = |more: &[&str]| parse(&[&base[..], more].concat());
        assert!(with(&["--port", "0", "/p"]).unwrap_err().contains("port"));
        assert!(with(&["--proxy-port", "70000"])
            .unwrap_err()
            .contains("port"));
        assert!(with(&["--proxy-port", "1", "--proxy-port", "2"])
            .unwrap_err()
            .contains("twice"));
        assert!(matches!(
            with(&[]),
            Ok(RunnerLine::World(args)) if args.proxy_port == poet_sandbox::DEFAULT_PROXY_PORT
        ));
    }

    #[test]
    fn a_clones_command_line_reads_back_and_a_worlds_stays_a_worlds() {
        let args = CloneArgs {
            socket: "/tmp/c.sock".into(),
            state: "/tmp/s/kept-1.state".into(),
            image: "/tmp/s/kept-1.img".into(),
            shared: vec!["/packs/root.img".into(), "/packs/rust.img".into()],
            priority: ClonePriority::Background,
            read_ahead: Some("/tmp/clone-ra.txt".into()),
        };
        let words = args.to_command_line();
        assert_eq!(RunnerLine::parse(&words[2..]), Ok(RunnerLine::Clone(args)));
        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(matches!(
            parse(&["--clone", "s", "--socket", "a", "--image", "i"]),
            Ok(RunnerLine::Clone(args)) if args.priority == ClonePriority::Normal
        ));
        assert!(matches!(
            parse(&["--clone", "s", "--socket", "a", "--image", "i", "--priority", "utility"]),
            Ok(RunnerLine::Clone(args)) if args.priority == ClonePriority::Utility
        ));
        assert!(parse(&["--clone", "s", "--priority", "idle"])
            .unwrap_err()
            .contains("--priority"));
        assert!(parse(&[
            "--clone",
            "s",
            "--priority",
            "normal",
            "--priority",
            "utility"
        ])
        .unwrap_err()
        .contains("twice"));
        assert!(parse(&["--clone", "s", "--socket", "a"])
            .unwrap_err()
            .contains("--image"));
        assert!(parse(&["--clone", "s", "--clone", "t"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--clone", "s", "--root", "r"])
            .unwrap_err()
            .contains("unknown"));
        assert!(parse(&["--clone"]).unwrap_err().contains("value"));
        assert!(matches!(
            parse(&["--socket", "a", "--scratch", "s", "--root", "r"]),
            Ok(RunnerLine::World(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_runners_own_requests_and_the_wires_read_back_as_written() {
        let run = RunRequest {
            argv: vec![b"cat".to_vec()],
            dir: Some(b"/work".to_vec()),
            env: vec![(b"A".to_vec(), b"b".to_vec())],
        };
        for asked in [
            Asked::Wire(Request::Ping),
            Asked::Wire(Request::Run(run.clone())),
            Asked::WritableKeep(run.clone()),
            Asked::WritableClone([1; 7], vec![0, 255]),
            Asked::Keep(run),
            Asked::Clone(b"task 1\n".to_vec()),
            Asked::Clone(vec![]),
            Asked::CheckedClone([0, 1, 2, 3, 4, 5, u64::MAX], vec![0, 255]),
        ] {
            let mut bytes = vec![];
            write_asked(&mut bytes, &asked).unwrap();
            assert_eq!(read_asked(&mut bytes.as_slice()).unwrap(), Some(asked));
        }
        let mut too_much = vec![];
        let big = Asked::Clone(vec![0; INPUT_LIMIT + 1]);
        assert!(write_asked(&mut too_much, &big).is_err());
        let big = Asked::CheckedClone([0; 7], vec![0; INPUT_LIMIT + 1]);
        assert!(write_asked(&mut too_much, &big).is_err());
        let mut short = vec![];
        write_frame(&mut short, &[ASK_CHECKED_CLONE, 0], CHECKED_LIMIT).unwrap();
        assert!(read_asked(&mut short.as_slice()).is_err());
    }

    #[test]
    fn the_help_names_every_exit_code() {
        let help = help();
        for code in [
            EXIT_USAGE,
            EXIT_NO_PLATFORM,
            EXIT_FAILED,
            EXIT_PROTOCOL,
            EXIT_ENTITLEMENT,
        ] {
            assert!(help.contains(&code.to_string()), "{code}");
        }
        assert!(help.contains(&format!("--protocol {PROTOCOL}")));
        assert!(help.contains("--read-ahead"));
    }

    #[test]
    fn read_ahead_ranges_round_trip_and_reject_malformed_lines() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ra.txt");
        let ranges = vec![
            ReadAheadRange::new(ReadAheadTarget::Image, 4096, 16384),
            ReadAheadRange::new(ReadAheadTarget::Base, 0, 65536),
            ReadAheadRange::shared(0, 8192, 32768),
            ReadAheadRange::from_holder(poet_vm_image::Holder::Shared(2), 16384, 4096),
        ];
        write_read_ahead_file(&file, &ranges).unwrap();
        assert_eq!(read_read_ahead_file(&file), Ok(ranges));

        let bad = dir.path().join("bad.txt");
        std::fs::write(&bad, "unknown 0 10\n").unwrap();
        assert!(read_read_ahead_file(&bad)
            .unwrap_err()
            .contains("unknown read-ahead target"));
        std::fs::write(&bad, "shared:abc 0 10\n").unwrap();
        assert!(read_read_ahead_file(&bad)
            .unwrap_err()
            .contains("shared image index"));
        std::fs::write(&bad, "image 0\n").unwrap();
        assert!(read_read_ahead_file(&bad).unwrap_err().contains("expected"));

        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(parse(&[
            "--socket",
            "a",
            "--scratch",
            "s",
            "--root",
            "r",
            "--read-ahead",
            "a",
            "--read-ahead",
            "b"
        ])
        .unwrap_err()
        .contains("twice"));
        assert!(parse(&[
            "--clone",
            "s",
            "--socket",
            "a",
            "--image",
            "i",
            "--read-ahead",
            "a",
            "--read-ahead",
            "b"
        ])
        .unwrap_err()
        .contains("twice"));
    }
}

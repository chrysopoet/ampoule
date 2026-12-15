//! The machine contract against real microVMs. They need a Mac with libkrun installed, the image
//! built by `image/build`, and the hypervisor entitlement, so they are ignored by default:
//!
//! ```sh
//! AMPOULE_TEST_IMAGE=~/.chrysopoet/ampoule/images/<digest>/rootfs cargo test -p ampoule-krun -- --ignored
//! ```
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

use ampoule_krun::KrunMachine;
use ampoule_sandbox::{Access, ErrorCode, Grant, GuestCommand, GuestExit, Machine, World};
use ampoule_testkit::machine_contract::shell::{self, sh};
use ampoule_testkit::machine_contract::{command, Subject};
use sequester_process::System;

/// A folder for this run of the tests: the signed runner and the cloned images.
fn scratch() -> &'static Path {
    static SCRATCH: OnceLock<tempfile::TempDir> = OnceLock::new();
    SCRATCH.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

/// The runner, copied and signed with the hypervisor entitlement. A signed binary is the only
/// kind macOS lets use the hypervisor.
fn runner() -> &'static Path {
    static RUNNER: OnceLock<PathBuf> = OnceLock::new();
    RUNNER.get_or_init(|| {
        let copy = scratch().join("ampoule-krun-runner");
        std::fs::copy(env!("CARGO_BIN_EXE_ampoule-krun-runner"), &copy).unwrap();
        let entitlements = Path::new(env!("CARGO_MANIFEST_DIR")).join("hypervisor.entitlements");
        let signed = Command::new("codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(entitlements)
            .arg(&copy)
            .status()
            .expect("codesign (the Xcode command-line tools)");
        assert!(signed.success(), "the runner could not be signed");
        copy
    })
}

/// The image the guests boot from. The guest writes to its root, so each world gets a clone.
fn image() -> PathBuf {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let source = std::env::var("AMPOULE_TEST_IMAGE")
        .expect("AMPOULE_TEST_IMAGE names the image folder built by image/build");
    let to = scratch().join(format!(
        "root{}",
        COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let cloned = Command::new("cp")
        .args(["-c", "-R", "-p", &source])
        .arg(&to)
        .status()
        .unwrap();
    assert!(cloned.success(), "the image could not be cloned");
    to
}

struct Real;

impl Subject for Real {
    fn machine(&self) -> Box<dyn Machine> {
        Box::new(KrunMachine::new(Box::<System>::default(), runner()))
    }
    fn expected_build(&self) -> String {
        ampoule_agent_build()
    }
    fn world(&self, grants: Vec<Grant>) -> World {
        World {
            root_image: None,
            image: image(),
            image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            grants,
            memory_mib: 512,
            cpus: 2,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        }
    }
    fn exits(&self, code: i32, stdout: &str, stderr: &str) -> GuestCommand {
        shell::exits(code, stdout, stderr)
    }
    fn missing(&self) -> GuestCommand {
        shell::missing()
    }
    fn writes(&self, path: &str, text: &str) -> GuestCommand {
        shell::writes(path, text)
    }
    fn reads(&self, path: &str) -> GuestCommand {
        shell::reads(path)
    }
    fn hangs(&self) -> GuestCommand {
        shell::hangs()
    }
    fn writes_late(&self, path: &str, delay_ms: u64) -> GuestCommand {
        shell::writes_late(path, delay_ms)
    }
    fn speaks_then_hangs(&self) -> GuestCommand {
        shell::speaks_then_hangs()
    }
    fn terminal_echo(&self) -> GuestCommand {
        shell::terminal_echo()
    }
    fn floods(&self, bytes: usize) -> GuestCommand {
        shell::floods(bytes)
    }
}

/// The build the agent in the image reports: the version of this workspace's agent.
fn ampoule_agent_build() -> String {
    format!("ampoule-agent {}", env!("CARGO_PKG_VERSION"))
}

ampoule_testkit::machine_contract!(Real, #[ignore = "needs libkrun, the image and the hypervisor entitlement"]);

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_guest_has_no_network_device_and_no_other_mount() {
    let machine = Real.machine();
    let world = Real.world(vec![]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let report = guest.check().unwrap();
    assert!(report.interfaces.is_empty());
    assert!(report.mounts.is_empty());
    let outcome = guest.exec(&command(&["ls", "/sys/class/net"])).unwrap();
    assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "lo");
    guest.stop().unwrap();
}

/// A read-only share is read without open and release: the guest reads whole files, a
/// range of a large one, an empty one and a script it runs, and still cannot write.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_read_only_share_is_read_without_a_handle() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(folder.path().join("big"), &big).unwrap();
    std::fs::write(folder.path().join("small"), "hello").unwrap();
    std::fs::write(folder.path().join("empty"), "").unwrap();
    // More files than the file server keeps open, read one after another and again.
    std::fs::create_dir(folder.path().join("many")).unwrap();
    for n in 1..=100 {
        std::fs::write(folder.path().join(format!("many/{n}")), format!("{n}\n")).unwrap();
    }
    std::fs::create_dir(folder.path().join("sub")).unwrap();
    let script = folder.path().join("sub/run.sh");
    std::fs::write(&script, "#!/bin/sh\necho ran\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let machine = Real.machine();
    let world = Real.world(vec![Grant {
        host: folder.path().to_path_buf(),
        guest: "/share".into(),
        access: Access::ReadOnly,
    }]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let text =
        "wc -c < /share/big; od -An -tu1 -j 2999995 -N 5 /share/big; cat /share/small; echo; \
                wc -c < /share/empty; /share/sub/run.sh; cat /share/small /share/small; echo; \
                for round in 1 2; do for n in $(seq 1 100); do cat /share/many/$n; done | awk '{s+=$1} END{print s}'; done; \
                if echo x > /share/new 2>/dev/null; then echo wrote; else echo refused; fi";
    let outcome = guest.exec(&command(&["sh", "-c", text])).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    let lines: Vec<String> = String::from_utf8_lossy(&outcome.stdout)
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let tail: Vec<String> = big[2_999_995..].iter().map(|b| b.to_string()).collect();
    assert_eq!(
        lines,
        [
            "3000000",
            &tail.join(" "),
            "hello",
            "0",
            "ran",
            "hellohello",
            "5050",
            "5050",
            "refused"
        ]
    );
    guest.stop().unwrap();
}

/// An overlay over a read-only share lists, reads, copies up and deletes: the share
/// refuses extended attributes, and the overlay still works without them.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn an_overlay_over_a_read_only_share_works_without_extended_attributes() {
    let lower = tempfile::tempdir().unwrap();
    let layer = tempfile::tempdir().unwrap();
    std::fs::create_dir(layer.path().join("upper")).unwrap();
    std::fs::create_dir(layer.path().join("work")).unwrap();
    std::fs::create_dir(lower.path().join("sub")).unwrap();
    std::fs::write(lower.path().join("a"), "A\n").unwrap();
    std::fs::write(lower.path().join("sub/b"), "B\n").unwrap();

    let machine = Real.machine();
    let world = World {
        overlay: Some(ampoule_sandbox::Overlay {
            target: "/work".into(),
            lower: "/lower".into(),
            upper: "/layer/upper".into(),
            work: "/layer/work".into(),
        }),
        ..Real.world(vec![
            Grant {
                host: lower.path().to_path_buf(),
                guest: "/lower".into(),
                access: Access::ReadOnly,
            },
            Grant {
                host: layer.path().to_path_buf(),
                guest: "/layer".into(),
                access: Access::ReadWrite,
            },
        ])
    };
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let text = "find /work | sort | tr '\\n' ' '; echo; cat /work/a /work/sub/b; \
                echo more >> /work/a; cat /work/a; echo new > /work/sub/c; rm -r /work/sub; ls /work";
    let outcome = guest.exec(&command(&["sh", "-c", text])).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    let lines: Vec<String> = String::from_utf8_lossy(&outcome.stdout)
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        lines,
        [
            "/work /work/a /work/sub /work/sub/b ",
            "A",
            "B",
            "A",
            "more",
            "a"
        ]
    );
    guest.stop().unwrap();
    // The share is never written: the edit is in the layer, and the workspace is as it was.
    assert_eq!(
        std::fs::read_to_string(lower.path().join("a")).unwrap(),
        "A\n"
    );
    assert_eq!(
        std::fs::read_to_string(layer.path().join("upper/a")).unwrap(),
        "A\nmore\n"
    );
}

/// A read-only share reports a file's mode and owner as the host has them: the
/// attribute in which the file server keeps a guest's own mode is not read there.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_read_only_share_reports_the_host_mode_and_owner() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("f");
    std::fs::write(&file, "x").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let set = Command::new("xattr")
        .args(["-w", "user.containers.override_stat", "0:0:0100755"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(set.success());
    let owner = std::fs::metadata(&file).unwrap().uid();

    let machine = Real.machine();
    let world = Real.world(vec![Grant {
        host: folder.path().to_path_buf(),
        guest: "/share".into(),
        access: Access::ReadOnly,
    }]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let outcome = guest
        .exec(&command(&["stat", "-c", "%a %u", "/share/f"]))
        .unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(
        String::from_utf8_lossy(&outcome.stdout).trim(),
        format!("640 {owner}")
    );
    guest.stop().unwrap();
}

/// A read-only share's folders are listed from the guest's cache, and a file the host
/// adds is listed once the folder's attributes are refreshed, within the attribute timeout.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_read_only_share_lists_from_its_cache_and_sees_a_new_file() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("d")).unwrap();
    for name in ["a", "b"] {
        std::fs::write(folder.path().join("d").join(name), name).unwrap();
    }
    let machine = Real.machine();
    let world = Real.world(vec![Grant {
        host: folder.path().to_path_buf(),
        guest: "/share".into(),
        access: Access::ReadOnly,
    }]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    // The agent gave the share a read-ahead of 1 MiB.
    let read_ahead = guest
        .exec(&command(&[
            "sh",
            "-c",
            "cat /sys/class/bdi/$(mountpoint -d /share)/read_ahead_kb",
        ]))
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&read_ahead.stdout).trim(), "1024");
    let mut list = || {
        let outcome = guest.exec(&command(&["ls", "/share/d"])).unwrap();
        assert_eq!(outcome.exit, GuestExit::Code(0));
        String::from_utf8_lossy(&outcome.stdout)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(list(), "a b");
    assert_eq!(list(), "a b");
    std::fs::write(folder.path().join("d/c"), "c").unwrap();
    let started = std::time::Instant::now();
    loop {
        if list() == "a b c" {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the new file was not listed"
        );
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_stopped_guest_reports_the_memory_its_world_held() {
    let machine = Real.machine();
    let world = Real.world(vec![]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    // Touch 64 MiB in the guest, so the world's memory is more than the runner's own.
    let outcome = guest
        .exec(&command(&[
            "sh",
            "-c",
            "head -c 67108864 /dev/zero > /dev/shm/fill",
        ]))
        .unwrap();
    assert_eq!(outcome.exit, ampoule_sandbox::GuestExit::Code(0));
    let usage = guest.stop().unwrap();
    let held = usage
        .peak_footprint
        .or(usage.peak_memory)
        .expect("macOS gives the world's memory");
    assert!(
        held >= 64 << 20,
        "the world's memory counts the guest's: {usage:?}"
    );
    assert_eq!(usage.peak_footprint.is_some(), cfg!(target_os = "macos"));
}

/// The memory macOS charges the process `pid`, in bytes.
fn phys_footprint(pid: i32) -> u64 {
    // SAFETY: `info` is a `rusage_info_v4`, the struct the flavour `RUSAGE_INFO_V4` fills.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V4,
            &mut info as *mut _ as *mut libc::rusage_info_t,
        )
    };
    assert_eq!(result, 0, "the footprint of {pid} cannot be read");
    info.ri_phys_footprint
}

/// Waits up to 30 s for the footprint of `pid` to fall to `limit` bytes, and returns the last
/// reading.
fn footprint_falls_to(pid: i32, limit: u64) -> u64 {
    let started = std::time::Instant::now();
    loop {
        let now = phys_footprint(pid);
        if now <= limit || started.elapsed() > std::time::Duration::from_secs(30) {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_world_gives_back_the_memory_its_guest_freed_and_its_file_cache() {
    // A runner of its own, so its process is found by its path while other tests run.
    let copy = scratch().join("ampoule-krun-runner-memory");
    std::fs::copy(runner(), &copy).unwrap();
    let machine = KrunMachine::new(Box::<System>::default(), &copy);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("big"), vec![7u8; 384 << 20]).unwrap();
    let mut world = Real.world(vec![Grant {
        host: folder.path().to_path_buf(),
        guest: "/share".into(),
        access: Access::ReadOnly,
    }]);
    world.memory_mib = 1024;
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&machine, &world, &Real.expected_build()).unwrap();
    let found = Command::new("pgrep")
        .args(["-f", &format!("^{} ", copy.display())])
        .output()
        .unwrap();
    let pid: i32 = String::from_utf8(found.stdout)
        .unwrap()
        .trim()
        .parse()
        .expect("one runner");
    std::thread::sleep(std::time::Duration::from_secs(3));
    let idle = phys_footprint(pid);
    let near_idle = idle + (96 << 20);

    // A program touches 512 MiB and ends: libkrun's replace mode gives the freed pages back.
    let filled = guest
        .exec(&command(&[
            "dd",
            "if=/dev/zero",
            "of=/dev/null",
            "bs=512M",
            "count=1",
        ]))
        .unwrap();
    assert_eq!(filled.exit, GuestExit::Code(0));
    assert!(
        phys_footprint(pid) > idle + (400 << 20),
        "the guest touched 512 MiB"
    );
    let after = footprint_falls_to(pid, near_idle);
    assert!(
        after <= near_idle,
        "freed memory stays held: idle {idle}, now {after}"
    );

    // A file read through a share fills the guest's cache: the agent drops it.
    let read = guest
        .exec(&command(&["sh", "-c", "cat /share/big > /dev/null"]))
        .unwrap();
    assert_eq!(read.exit, GuestExit::Code(0));
    let after = footprint_falls_to(pid, near_idle);
    assert!(
        after <= near_idle,
        "the file cache stays held: idle {idle}, now {after}"
    );
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_page_the_guest_wrote_through_a_share_is_charged_once() {
    // A runner of its own, so its process is found by its path while other tests run.
    let copy = scratch().join("ampoule-krun-runner-charge");
    std::fs::copy(runner(), &copy).unwrap();
    let machine = KrunMachine::new(Box::<System>::default(), &copy);
    let folder = tempfile::tempdir().unwrap();
    let mut world = Real.world(vec![Grant {
        host: folder.path().to_path_buf(),
        guest: "/share".into(),
        access: Access::ReadWrite,
    }]);
    world.memory_mib = 1024;
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&machine, &world, &Real.expected_build()).unwrap();
    let found = Command::new("pgrep")
        .args(["-f", &format!("^{} ", copy.display())])
        .output()
        .unwrap();
    let pid: i32 = String::from_utf8(found.stdout)
        .unwrap()
        .trim()
        .parse()
        .expect("one runner");
    std::thread::sleep(std::time::Duration::from_secs(3));
    let idle = phys_footprint(pid);

    // The guest writes 64 MiB through the share and keeps the pages in its file cache, below what
    // the agent drops. The VMM read them to write the file, so before the patch of ADR 494k macOS
    // charged them twice for as long as the guest kept them.
    let wrote = guest
        .exec(&command(&[
            "sh",
            "-c",
            "echo 1 > /proc/sys/vm/drop_caches && dd if=/dev/zero of=/share/out bs=1M count=64 && sync",
        ]))
        .unwrap();
    assert_eq!(wrote.exit, GuestExit::Code(0));
    // Two sweeps of the VMM's mappings.
    std::thread::sleep(std::time::Duration::from_secs(5));
    let now = phys_footprint(pid);
    assert_eq!(
        std::fs::metadata(folder.path().join("out")).unwrap().len(),
        64 << 20
    );
    assert!(
        now <= idle + (96 << 20),
        "64 MiB written is charged twice: idle {idle}, now {now}"
    );
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_guest_killed_under_a_command_is_lost() {
    let machine = Real.machine();
    let world = Real.world(vec![]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    // The guest powers itself off in the middle of a command, through the kernel: the image has
    // no poweroff.
    let outcome = guest.exec(&command(&[
        "sh",
        "-c",
        "echo before; echo o > /proc/sysrq-trigger; sleep 30",
    ]));
    match outcome {
        Err(error) => assert_eq!(error.code(), ErrorCode::GuestLost),
        Ok(o) => panic!("the command ended: {:?}", o.exit),
    }
    let _ = guest.stop();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_guest_with_a_relay_has_the_relay_device_and_still_no_network_interface() {
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Egress, EgressRules};
    let folder = tempfile::tempdir().unwrap();
    let rules = EgressRules::default();
    let relay = RelayEgress::new(folder.path()).open(&rules).unwrap();
    let machine = Real.machine();
    let world = World {
        relay: Some(relay.address().to_path_buf()),
        trust: None,
        ..Real.world(vec![])
    };
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let outcome = guest.exec(&command(&["ls", "/sys/class/net"])).unwrap();
    assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "lo");
    guest.stop().unwrap();
    relay.close().unwrap();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_command_runs_in_the_directory_it_is_given() {
    let machine = Real.machine();
    let world = Real.world(vec![]);
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let mut pwd = command(&["pwd"]);
    pwd.dir = Some("/tmp".to_string());
    let outcome = guest.exec(&pwd).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "/tmp");
    guest.stop().unwrap();
    let _ = Access::ReadOnly;
}

/// A disk is attached read-only and mounted at the path the world names, in the order the
/// disks are given, and a write into it fails. The disks are written by the carboy adapter: each a
/// carboy image and its sidecar, which the guest mounts with the image as its extra device.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn disks_are_mounted_read_only_at_their_paths_in_the_order_given() {
    use ampoule_carboy::CarboyWriter;
    use ampoule_sandbox::{Disk, DiskWriter};

    let dir = tempfile::tempdir().unwrap();
    let mut disks = vec![];
    for (name, text) in [("a", "alpha"), ("b", "beta"), ("c", "gamma")] {
        let folder = dir.path().join(name);
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::write(folder.join("bin/word"), text).unwrap();
        std::os::unix::fs::symlink("word", folder.join("bin/link")).unwrap();
        let image = dir.path().join(format!("{name}.img"));
        CarboyWriter
            .write(&folder, &image, &AtomicBool::new(false))
            .unwrap();
        disks.push(Disk::of(image, format!("/disks/{name}")));
    }
    let machine = Real.machine();
    let world = World {
        disks,
        ..Real.world(vec![])
    };
    // The start checks refuse a guest in which a disk is not mounted read-only at its path.
    let (mut guest, report) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    for path in ["/disks/a", "/disks/b", "/disks/c"] {
        assert!(report.mounts.iter().any(|m| m.path == path && m.read_only));
    }
    for (name, text) in [("a", "alpha"), ("b", "beta"), ("c", "gamma")] {
        let read = guest
            .exec(&command(&["cat", &format!("/disks/{name}/bin/link")]))
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&read.stdout), text, "disk {name}");
    }
    let write = guest.exec(&sh("echo x > /disks/a/new", &[])).unwrap();
    assert_ne!(
        write.exit,
        GuestExit::Code(0),
        "a write into a disk must fail"
    );
    guest.stop().unwrap();
}

/// A read-only grant of many small files, on a real machine and through the whole sandbox, is
/// written as a disk by the carboy adapter, mounted read-only in the guest at the grant's path, read
/// there, refused a write, named in the receipt as a disk with its image's digest, and its image is
/// gone when the run ends. A grant of a few files stays a share.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_read_only_grant_of_many_small_files_is_a_disk_in_the_guest_and_its_image_is_removed() {
    use ampoule_carboy::CarboyWriter;
    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{EgressRules, GrantTransport, Request, Sandbox};

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("notes.txt"), "before").unwrap();
    let many = scratch.path().join("many");
    std::fs::create_dir_all(many.join("sub")).unwrap();
    for n in 0..1100 {
        std::fs::write(many.join(format!("sub/f{n:04}")), format!("file {n}")).unwrap();
    }
    std::os::unix::fs::symlink("sub/f0001", many.join("link")).unwrap();
    let few = scratch.path().join("few");
    std::fs::create_dir(&few).unwrap();
    std::fs::write(few.join("a"), "few").unwrap();
    let disks = scratch.path().join("disks");
    std::fs::create_dir(&disks).unwrap();

    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let writer = CarboyWriter;
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    )
    .with_disks(&writer, &disks);
    let script = concat!(
        "ls /many/sub | wc -l; cat /many/link; echo; cat /few/a; echo; ",
        "if echo x > /many/new 2>/dev/null; then echo wrote; else echo refused; fi"
    );
    let (outcome, run) = sandbox
        .run(
            Request {
                source: project,
                image: image(),
                image_digest: image_digest(),
                grants: vec![
                    Grant {
                        host: many,
                        guest: "/many".into(),
                        access: Access::ReadOnly,
                    },
                    Grant {
                        host: few,
                        guest: "/few".into(),
                        access: Access::ReadOnly,
                    },
                ],
                rules: EgressRules::default(),
                memory_mib: 512,
                cpus: 2,
                review: vec![],
                toolchains: vec![],
                ports: vec![],
                proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
                sockets: vec![],
                tier: ampoule_sandbox::TierChoice::Auto,
                root_image: None,
                terminal: false,
                layer: false,
            },
            sh(script, &[]),
        )
        .unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    let text = String::from_utf8_lossy(&outcome.stdout);
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        ["1100", "file 1", "few", "refused"],
        "{text}"
    );
    let record = |guest: &str| {
        run.receipt
            .grants
            .iter()
            .find(|g| g.guest == guest)
            .unwrap()
    };
    assert_eq!(record("/many").transport, GrantTransport::Disk);
    assert_eq!(
        record("/many").image_digest.as_ref().map(String::len),
        Some(64)
    );
    assert_eq!(record("/few").transport, GrantTransport::Share);
    assert_eq!(
        std::fs::read_dir(&disks).unwrap().count(),
        0,
        "the image and its sidecar are gone when the run ends"
    );
}

/// The whole path of a request from a command in a guest: its HTTP client goes to the guest's proxy,
/// the agent carries it to the relay, the relay sends an allowed host's request on to a stand-in on
/// this machine with the real secret in place of the placeholder, and refuses any other host.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_command_reaches_an_allowed_host_through_the_relay_and_no_other() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Decision, Egress, Host, Secret, SecretBinding};

    // The stand-in host: it answers with the Authorization header it got, and keeps what it got.
    let stand_in = TcpListener::bind("127.0.0.1:0").unwrap();
    let stand_in_address = stand_in.local_addr().unwrap();
    let received: std::sync::Arc<Mutex<Vec<String>>> = Default::default();
    let seen = received.clone();
    std::thread::spawn(move || {
        for mut stream in stand_in.incoming().flatten() {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let text = String::from_utf8_lossy(&head).into_owned();
            let auth = text
                .lines()
                .find_map(|line| line.strip_prefix("Authorization: "))
                .unwrap_or("none")
                .to_string();
            seen.lock().unwrap().push(text);
            let body = format!("auth={auth}");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });

    let folder = tempfile::tempdir().unwrap();
    let host = |name: &str| Host::new(name).unwrap();
    let rules = ampoule_sandbox::EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(host("stand-in.test"))],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host("stand-in.test")],
        }],
        vec![Secret::new("TOKEN", "real-secret-value").unwrap()],
    )
    .unwrap();
    let relay = RelayEgress::with_local_resolver(folder.path(), move |name: &str| {
        if name.starts_with("stand-in.test:") {
            Ok(stand_in_address)
        } else {
            Err(std::io::Error::other("not a stand-in host"))
        }
    })
    .open(&rules)
    .unwrap();

    let machine = Real.machine();
    let world = World {
        relay: Some(relay.address().to_path_buf()),
        trust: None,
        ..Real.world(vec![])
    };
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();

    let allowed = guest
        .exec(&command(&[
            "wget",
            "-q",
            "-O",
            "-",
            "--header",
            "Authorization: Bearer ampoule-placeholder-TOKEN",
            "http://stand-in.test/data",
        ]))
        .unwrap();
    assert_eq!(
        allowed.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&allowed.stdout),
        "auth=Bearer real-secret-value"
    );

    let refused = guest
        .exec(&command(&["wget", "-q", "-O", "-", "http://evil.test/"]))
        .unwrap();
    assert_ne!(
        refused.exit,
        GuestExit::Code(0),
        "a host that is not allowed answered"
    );

    guest.stop().unwrap();
    let decisions = relay.close().unwrap();
    assert_eq!(
        decisions,
        vec![
            Decision {
                host: "stand-in.test".into(),
                port: 80,
                path: "/data".into(),
                allowed: true,
                // The entry that allowed it, and the address it reached.
                allowed_by: Some("stand-in.test".into()),
                address: Some(std::net::Ipv4Addr::LOCALHOST.into()),
                substitutions: 1,
            },
            Decision {
                host: "evil.test".into(),
                port: 80,
                path: "/".into(),
                allowed: false,
                allowed_by: None,
                address: None,
                substitutions: 0,
            },
        ]
    );
    let stand_in_saw = received.lock().unwrap();
    assert_eq!(stand_in_saw.len(), 1, "only the allowed host was contacted");
    assert!(stand_in_saw[0].contains("Authorization: Bearer real-secret-value"));
}

/// One call, `Sandbox::run`, on a real microVM: the real copy, the real relay and libkrun. A command
/// in the guest writes into its copy and makes an allowed request through the relay; the run's receipt
/// records the change, the allowed request and the refused one, and the project is changed only when
/// the caller applies the copy.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_run_through_the_sandbox_records_what_the_guest_did_on_a_real_machine() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{EgressRules, Host, Request, Sandbox, Secret, SecretBinding};

    let stand_in = TcpListener::bind("127.0.0.1:0").unwrap();
    let stand_in_address = stand_in.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in stand_in.incoming().flatten() {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let body = "stand-in answer";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("notes.txt"), "before").unwrap();

    let host = |name: &str| Host::new(name).unwrap();
    let rules = EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(host("stand-in.test"))],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host("stand-in.test")],
        }],
        vec![Secret::new("TOKEN", "real-secret-value").unwrap()],
    )
    .unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress =
        RelayEgress::with_local_resolver(scratch.path().join("relays"), move |name: &str| {
            if name.starts_with("stand-in.test:") {
                Ok(stand_in_address)
            } else {
                Err(std::io::Error::other("not a stand-in host"))
            }
        });
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );

    let digest = image_digest();
    let script = concat!(
        "echo added > /work/added.txt; echo changed > /work/notes.txt; ",
        "wget -q -O /work/answer.txt --header 'Authorization: Bearer ampoule-placeholder-TOKEN' http://stand-in.test/data; ",
        "wget -q -O /dev/null http://evil.test/"
    );
    let (_outcome, run) = sandbox
        .run(
            Request {
                source: project.clone(),
                image: image(),
                image_digest: digest,
                grants: vec![],
                rules,
                memory_mib: 512,
                cpus: 2,
                review: vec![],
                toolchains: vec![],
                ports: vec![],
                proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
                sockets: vec![],
                tier: ampoule_sandbox::TierChoice::Auto,
                root_image: None,
                terminal: false,
                layer: false,
            },
            sh(script, &[]),
        )
        .unwrap();
    let mut run = run;

    assert_eq!(
        run.receipt.changeset.added.len(),
        2,
        "{:?}",
        run.receipt.changeset
    );
    assert_eq!(
        run.receipt.changeset.changed,
        [ampoule_sandbox::Change::file("notes.txt")]
    );
    assert_eq!(
        std::fs::read_to_string(project.join("notes.txt")).unwrap(),
        "before"
    );
    let allowed: Vec<_> = run.receipt.decisions.iter().filter(|d| d.allowed).collect();
    let refused: Vec<_> = run
        .receipt
        .decisions
        .iter()
        .filter(|d| !d.allowed)
        .collect();
    assert_eq!(allowed.len(), 1);
    assert_eq!(allowed[0].substitutions, 1);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].host, "evil.test");
    assert!(!format!("{:?}", run.receipt).contains("real-secret-value"));

    run.apply().unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("notes.txt")).unwrap(),
        "changed\n"
    );
    assert!(project.join("added.txt").exists());
}

/// The digest of the image under test, which the image's build names as its folder.
fn image_digest() -> String {
    let source = std::env::var("AMPOULE_TEST_IMAGE").expect("AMPOULE_TEST_IMAGE");
    std::path::Path::new(&source)
        .parent()
        .and_then(|p| p.file_name())
        .expect("the image is in its digest's folder")
        .to_string_lossy()
        .into_owned()
}

/// HTTPS from a command in a guest: a `CONNECT` through the guest's proxy port reaches an allowed host
/// on port 443 as a tunnel, the bytes come back both ways, and a host that is not allowed is refused.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_command_opens_a_tunnel_to_an_allowed_host_and_is_refused_for_another() {
    use std::io::Read;
    use std::net::TcpListener;

    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Egress, EgressRules, Host};

    // The stand-in for the allowed host: it echoes what it is sent.
    let echo = TcpListener::bind("127.0.0.1:0").unwrap();
    let echo_address = echo.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in echo.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buffer = [0u8; 256];
                while let Ok(read) = stream.read(&mut buffer) {
                    if read == 0 || std::io::Write::write_all(&mut stream, &buffer[..read]).is_err()
                    {
                        break;
                    }
                }
            });
        }
    });

    let folder = tempfile::tempdir().unwrap();
    let rules = EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(
            Host::new("open.test").unwrap(),
        )],
        vec![],
        vec![],
    )
    .unwrap();
    let relay = RelayEgress::with_local_resolver(folder.path(), move |_: &str| Ok(echo_address))
        .open(&rules)
        .unwrap();
    let machine = Real.machine();
    // A proxy port set by the policy, not the default: the agent learns it at boot.
    let world = World {
        relay: Some(relay.address().to_path_buf()),
        trust: None,
        proxy_port: 3128,
        overlay: None,
        ..Real.world(vec![])
    };
    let (mut guest, _) =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let told = guest
        .exec(&command(&["sh", "-c", "echo \"$HTTP_PROXY $HTTPS_PROXY\""]))
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&told.stdout).trim(),
        "http://127.0.0.1:3128 http://127.0.0.1:3128"
    );

    // `busybox nc` sends the request to the guest's proxy port, and reads what comes back for a while.
    let mut through_proxy = |target: &str| {
        let script = format!(
            "(printf 'CONNECT {target} HTTP/1.1\r\n\r\nping'; sleep 2) | busybox nc 127.0.0.1 3128"
        );
        guest.exec(&command(&["sh", "-c", &script])).unwrap()
    };
    let allowed = through_proxy("open.test:443");
    let text = String::from_utf8_lossy(&allowed.stdout).into_owned();
    assert!(
        text.starts_with("HTTP/1.1 200 Connection Established"),
        "{text}"
    );
    assert!(
        text.ends_with("ping"),
        "the bytes did not come back: {text}"
    );

    let refused = through_proxy("evil.test:443");
    let text = String::from_utf8_lossy(&refused.stdout).into_owned();
    assert!(text.starts_with("HTTP/1.1 403 Forbidden"), "{text}");

    guest.stop().unwrap();
    let decisions = relay.close().unwrap();
    assert_eq!(decisions.len(), 2);
    assert!(decisions[0].allowed && decisions[0].port == 443);
    assert!(!decisions[1].allowed);
}

/// HTTPS inspection from a command in a guest: `wget` fetches an HTTPS address of a host
/// with a secret bound to it, through the guest's proxy; the relay's authority is in the guest's
/// trust (added to the run's image clone), the placeholder is replaced, and the stand-in host, whose
/// certificate a test authority signed, sees the real value.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_command_sends_a_secret_to_a_bound_https_host_through_inspection() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{EgressRules, Host, Request, Sandbox, Secret, SecretBinding};
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let ca_key = KeyPair::generate().unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_pem = ca.self_signed(&ca_key).unwrap().pem();
    let issuer = Issuer::new(ca, ca_key);
    let key = KeyPair::generate().unwrap();
    let certificate = CertificateParams::new(vec!["bound.test".to_string()])
        .unwrap()
        .signed_by(&key, &issuer)
        .unwrap();
    let config = Arc::new(
        rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der())),
            )
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut tls = rustls::StreamOwned::new(
                rustls::ServerConnection::new(config.clone()).unwrap(),
                stream,
            );
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                match tls.read(&mut byte) {
                    Ok(1) => head.push(byte[0]),
                    _ => break,
                }
            }
            recorded
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&head).into_owned());
            let body = "inspected";
            let _ = write!(
                tls,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let host = |name: &str| Host::new(name).unwrap();
    let rules = EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(host("bound.test"))],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host("bound.test")],
        }],
        vec![Secret::new("TOKEN", "real-secret-value").unwrap()],
    )
    .unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress =
        RelayEgress::with_local_resolver(scratch.path().join("relays"), move |name: &str| {
            if name.starts_with("bound.test:") {
                Ok(address)
            } else {
                Err(std::io::Error::other("not the stand-in"))
            }
        })
        .with_upstream_roots(ca_pem);
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );
    let (outcome, run) = sandbox
        .run(
            Request {
            source: project.clone(),
            image: image(),
            image_digest: ampoule_image::tree_digest(&image()).unwrap(),
            grants: vec![],
            rules,
            memory_mib: 512,
            cpus: 2,
            review: vec![],
            toolchains: vec![],
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            tier: ampoule_sandbox::TierChoice::Auto,
            root_image: None,
            terminal: false,
            layer: false,
            },
            sh(
                "wget -q -O /work/answer.txt --header 'Authorization: Bearer ampoule-placeholder-TOKEN' https://bound.test/data",
                &[],
            ),
        )
        .unwrap();
    assert_eq!(
        outcome.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(
        seen[0].contains("Authorization: Bearer real-secret-value"),
        "{}",
        seen[0]
    );
    assert_eq!(run.receipt.decisions.len(), 1);
    assert_eq!(run.receipt.decisions[0].port, 443);
    assert_eq!(run.receipt.decisions[0].substitutions, 1);
    assert_eq!(
        run.receipt.changeset.added,
        [ampoule_sandbox::Change::file("answer.txt")]
    );
}

/// A command has no terminal to wait on, and empty standard input, so neither `cat /dev/tty` nor
/// `read` waits for its limit; and it has the non-interactive defaults.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_command_in_a_sandbox_session_never_waits_for_input() {
    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{EgressRules, Request, Sandbox};

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );
    let mut session = sandbox
        .open(Request {
            source: project,
            image: image(),
            image_digest: image_digest(),
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 512,
            cpus: 2,
            review: vec![],
            toolchains: vec![],
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            tier: ampoule_sandbox::TierChoice::Auto,
            root_image: None,
            terminal: false,
            layer: false,
        })
        .unwrap();
    for script in ["cat /dev/tty", "read line"] {
        let mut command = sh(script, &[]);
        command.timeout = Some(std::time::Duration::from_secs(10));
        let started = std::time::Instant::now();
        let outcome = session.exec(command).unwrap();
        assert!(
            matches!(outcome.exit, GuestExit::Code(code) if code != 0),
            "{script}: {:?}",
            outcome.exit
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{script} waited"
        );
    }
    let outcome = session
        .exec(sh("echo \"$CI $PAGER $GIT_TERMINAL_PROMPT $TERM\"", &[]))
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&outcome.stdout), "1 cat 0 dumb\n");
    session.finish().unwrap();
}

/// A granted host port is reached at the guest's own 127.0.0.1 and the same port, and a port not
/// granted is not reachable.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_granted_host_port_is_reached_at_the_guests_loopback() {
    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{EgressRules, Request, Sandbox};
    use std::io::{Read, Write};

    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for connection in server.incoming().flatten() {
            let mut connection = connection;
            let mut head = [0u8; 1024];
            let _ = connection.read(&mut head);
            let _ = connection.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nhello-port",
            );
        }
    });
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let not_granted = other.local_addr().unwrap().port();

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );
    let mut session = sandbox
        .open(Request {
            source: project,
            image: image(),
            image_digest: image_digest(),
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 512,
            cpus: 2,
            review: vec![],
            toolchains: vec![],
            ports: vec![port],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            tier: ampoule_sandbox::TierChoice::Auto,
            root_image: None,
            terminal: false,
            layer: false,
        })
        .unwrap();
    let reached = session
        // BusyBox's wget does not read no_proxy; -Y off sends it straight to the address.
        .exec(sh(
            &format!("wget -Y off -q -O - http://127.0.0.1:{port}/"),
            &[],
        ))
        .unwrap();
    assert_eq!(
        reached.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&reached.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&reached.stdout), "hello-port");
    let refused = session
        .exec(sh(
            &format!("wget -q -T 3 -O - http://127.0.0.1:{not_granted}/"),
            &[],
        ))
        .unwrap();
    assert_ne!(
        refused.exit,
        GuestExit::Code(0),
        "a port not granted was reached"
    );
    drop(other);
    // 8080 is free in the guest: a server the agent starts there may take it.
    let served = session
        .exec(sh(
            "busybox nc -l -p 8080 > /tmp/got & sleep 1; echo up | busybox nc -w 2 127.0.0.1 8080; sleep 1; cat /tmp/got",
            &[],
        ))
        .unwrap();
    assert!(
        String::from_utf8_lossy(&served.stdout).contains("up"),
        "nothing listened on the guest's 8080: {}",
        String::from_utf8_lossy(&served.stderr)
    );
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.ports, [port]);
}

/// Folders a guest makes, empties and removes are in the changeset, and an apply leaves the
/// project's folders as the guest left them.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn folders_a_guest_makes_and_removes_are_applied() {
    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Change, EgressRules, Request, Sandbox};

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(project.join("old/sub")).unwrap();
    std::fs::write(project.join("old/f"), "x").unwrap();
    std::fs::create_dir_all(project.join("src/a")).unwrap();
    std::fs::write(project.join("src/a/lib.rs"), "fn f() {}").unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );
    let mut session = sandbox
        .open(Request {
            source: project.clone(),
            image: image(),
            image_digest: image_digest(),
            grants: vec![],
            rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
            memory_mib: 512,
            cpus: 2,
            review: vec![],
            toolchains: vec![],
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            tier: ampoule_sandbox::TierChoice::Auto,
            root_image: None,
            terminal: false,
            layer: false,
        })
        .unwrap();
    let outcome = session
        .exec(sh(
            "mkdir build && rm -r old && mv src/a src/b && mkdir -p x/y && touch x/y/f",
            &[],
        ))
        .unwrap();
    assert_eq!(
        outcome.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    let mut run = session.finish().unwrap();
    let changes = &run.receipt.changeset;
    for directory in ["build", "src/b", "x", "x/y"] {
        assert!(
            changes.added.contains(&Change::directory(directory)),
            "{directory} not added: {changes:?}"
        );
    }
    for directory in ["old", "old/sub", "src/a"] {
        assert!(
            changes.deleted.contains(&Change::directory(directory)),
            "{directory} not deleted: {changes:?}"
        );
    }
    run.apply().unwrap();
    assert!(project.join("build").is_dir());
    assert!(!project.join("old").exists());
    assert!(!project.join("src/a").exists());
    assert!(project.join("src/b/lib.rs").is_file());
    assert!(project.join("x/y/f").is_file());
}

/// A request over `project` for the tests of kept copies, with the real image.
fn kept_request(project: &Path) -> ampoule_sandbox::Request {
    ampoule_sandbox::Request {
        source: project.to_path_buf(),
        image: image(),
        image_digest: image_digest(),
        grants: vec![],
        rules: ampoule_sandbox::EgressRules::new(vec![], vec![], vec![]).unwrap(),
        memory_mib: 512,
        cpus: 2,
        review: vec![],
        toolchains: vec![],
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        tier: ampoule_sandbox::TierChoice::Auto,
        root_image: None,
        terminal: false,
        layer: false,
    }
}

/// A discard between two sessions is what the next session's guest reads at its first command, and
/// an apply from another thread while a command runs reaches the project. A
/// discard while the session runs is refused: the guest never reads a copy the host is writing.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_discard_between_sessions_is_what_the_next_guest_reads() {
    use ampoule_clone::{DiskCloner, DiskKept};
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Change, Changeset, Conflicts, ErrorCode, KeptCopies, Sandbox};

    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("notes.txt"), "the user's").unwrap();
    let cloner =
        DiskCloner::new(scratch.path().join("copies")).with_kept(scratch.path().join("kept"));
    let kept = DiskKept::new(scratch.path().join("kept"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );

    // The first session runs on a kept copy, which is what the lease protects.
    let id = {
        let mut copy = ampoule_sandbox::Cloner::clone_workspace(&cloner, &project).unwrap();
        copy.keep().unwrap()
    };
    // The first session: the guest reads the file, and writes it.
    let mut session = sandbox
        .open_kept(&kept, &id, kept_request(&project))
        .unwrap();
    let read = session.exec(sh("cat notes.txt", &[])).unwrap();
    assert_eq!(read.stdout, b"the user's");
    let wrote = session
        .exec(sh(
            "echo -n the-guest > notes.txt && cat notes.txt && echo -n done > done.txt",
            &[],
        ))
        .unwrap();
    assert_eq!(wrote.stdout, b"the-guest");
    let changes = session.changes().unwrap();
    let back = Changeset {
        changed: vec![Change::file("notes.txt")],
        ..Changeset::default()
    };
    let refused = changes.discard(&back, Conflicts::Take);
    assert_eq!(
        refused.err().map(|error| error.code()),
        Some(ErrorCode::KeptCopyBusy),
        "a discard while the session runs is refused"
    );
    // An apply from another thread while a command runs reaches the project.
    let applier_changes = changes.clone();
    let applier = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let listed = applier_changes.list().unwrap();
        applier_changes
            .apply(&listed.only(&Changeset {
                added: vec![Change::file("done.txt")],
                ..Changeset::default()
            }))
            .unwrap();
    });
    let slept = session.exec(sh("sleep 1", &[])).unwrap();
    assert_eq!(slept.exit, GuestExit::Code(0));
    applier.join().unwrap();
    assert_eq!(
        std::fs::read_to_string(project.join("done.txt")).unwrap(),
        "done"
    );
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.applied, [Change::file("done.txt")]);
    assert!(run.receipt.discarded.is_empty());
    drop(run);

    // Between sessions the caller discards. The next guest starts with an empty cache, and reads
    // the user's version at its first command.
    let mut copy = kept.open(&id).unwrap();
    copy.discard(&back, Conflicts::Take).unwrap();
    drop(copy);
    let mut next = sandbox
        .open_kept(&kept, &id, kept_request(&project))
        .unwrap();
    let again = next.exec(sh("cat notes.txt", &[])).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        "the user's",
        "the next guest read the guest's version after a discard on the host"
    );
    next.finish().unwrap();
}

/// A granted host socket is reached at the guest's own 127.0.0.1 and its port; a server that
/// listens only on a Unix socket, and on no TCP port, is reached.
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_granted_host_socket_is_reached_at_the_guests_loopback() {
    use ampoule_clone::DiskCloner;
    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{HostSocket, Sandbox};
    use std::io::{Read, Write};

    let sockets = tempfile::Builder::new()
        .prefix("s")
        .tempdir_in("/tmp")
        .unwrap();
    let path = sockets.path().join("service.sock");
    let server = std::os::unix::net::UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for connection in server.incoming().flatten() {
            let mut connection = connection;
            let mut head = [0u8; 1024];
            let _ = connection.read(&mut head);
            let _ = connection.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nhello-socket",
            );
        }
    });
    let scratch = tempfile::tempdir().unwrap();
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let cloner = DiskCloner::new(scratch.path().join("copies"));
    let egress = RelayEgress::new(scratch.path().join("relays"));
    let machine = KrunMachine::new(Box::<System>::default(), runner());
    let sandbox = Sandbox::new(
        &cloner,
        &machine,
        &egress,
        &ampoule_image::TreeImages,
        ampoule_agent_build(),
    );
    let mut request = kept_request(&project);
    request.sockets = vec![HostSocket {
        path: path.clone(),
        port: 7000,
    }];
    let mut session = sandbox.open(request).unwrap();
    let reached = session
        // BusyBox's wget does not read no_proxy; -Y off sends it straight to the address.
        .exec(sh("wget -Y off -q -O - http://127.0.0.1:7000/", &[]))
        .unwrap();
    assert_eq!(
        reached.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&reached.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&reached.stdout), "hello-socket");
    let other = session
        .exec(sh("wget -Y off -q -T 3 -O - http://127.0.0.1:7001/", &[]))
        .unwrap();
    assert_ne!(
        other.exit,
        GuestExit::Code(0),
        "a port with no grant was reached"
    );
    // The service starts again on a new socket at the same path: the next connection reaches it.
    std::fs::remove_file(&path).unwrap();
    let again = std::os::unix::net::UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for connection in again.incoming().flatten() {
            let mut connection = connection;
            let mut head = [0u8; 1024];
            let _ = connection.read(&mut head);
            let _ = connection.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nagain",
            );
        }
    });
    let restarted = session
        .exec(sh("wget -Y off -q -O - http://127.0.0.1:7000/", &[]))
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&restarted.stdout), "again");
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.sockets[0].port, 7000);
}

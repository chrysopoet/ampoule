//! The machine contract against real poet-vm guests. They need a Mac on Apple silicon, a userland
//! pack's image and the hypervisor entitlement, so they are ignored by default:
//!
//! ```sh
//! POET_SANDBOX_TEST_ROOT_IMAGE=~/.chrysopoet/poet-sandbox/toolchains/<digest>/pack.img cargo test -p poet-sandbox-engine -- --ignored
//! ```
//! ```
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use poet_proc_process::System;
use poet_sandbox::{
    boot_checked, Access, ErrorCode, Grant, GuestCommand, GuestExit, Machine, TierFeature, World,
};
use poet_sandbox_engine::BelljarMachine;
use poet_sandbox_testkit::machine_contract::{self, command, shell, Subject};

/// A folder for this run of the tests: the signed runner and the cloned roots.
fn scratch() -> &'static Path {
    static SCRATCH: OnceLock<tempfile::TempDir> = OnceLock::new();
    SCRATCH.get_or_init(|| tempfile::tempdir().unwrap()).path()
}

/// The runner, copied and signed with the hypervisor entitlement. A signed binary is the only
/// kind macOS lets use the hypervisor.
fn runner() -> &'static Path {
    static RUNNER: OnceLock<PathBuf> = OnceLock::new();
    RUNNER.get_or_init(|| {
        let copy = scratch().join("poet-sandbox-vm-runner");
        fs::copy(env!("CARGO_BIN_EXE_poet-sandbox-vm-runner"), &copy).unwrap();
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

/// A root folder for one world, empty: the world lies over the userland pack's image, read in
/// place, and its writes reach this folder.
fn root() -> PathBuf {
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let to = scratch().join(format!(
        "root{}",
        COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    fs::create_dir(&to).unwrap();
    to
}

struct Real;

impl Subject for Real {
    fn machine(&self) -> Box<dyn Machine> {
        Box::new(BelljarMachine::new(Box::<System>::default(), runner()))
    }
    fn expected_build(&self) -> String {
        poet_sandbox_engine::build()
    }
    fn world(&self, grants: Vec<Grant>) -> World {
        World {
            root_image: Some(root_image()),
            image: root(),
            image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            grants,
            memory_mib: 512,
            cpus: 2,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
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

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn the_machine_contract_passes_for_the_belljar_tier() {
    let ran = machine_contract::run_all_except(&Real, &[]);
    assert_eq!(ran.len(), machine_contract::CASES.len());
}

/// Two folders, one read-write at `/work` and one read-only at `/vendor`, as grants.
fn grants() -> (tempfile::TempDir, PathBuf, PathBuf, Vec<Grant>) {
    let dir = tempfile::tempdir().unwrap();
    let rw = fs::canonicalize(dir.path()).unwrap().join("rw");
    let ro = fs::canonicalize(dir.path()).unwrap().join("ro");
    fs::create_dir(&rw).unwrap();
    fs::create_dir(&ro).unwrap();
    let grants = vec![
        Grant {
            host: rw.clone(),
            guest: "/work".into(),
            access: Access::ReadWrite,
        },
        Grant {
            host: ro.clone(),
            guest: "/vendor".into(),
            access: Access::ReadOnly,
        },
    ];
    (dir, rw, ro, grants)
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_write_under_a_read_only_grant_is_refused_and_never_reaches_its_folder() {
    let (_dir, _rw, ro, grants) = grants();
    fs::write(ro.join("kept.txt"), "the host's").unwrap();
    let world = Real.world(grants);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    for script in [
        "printf no > /vendor/made.txt",
        "printf changed > /vendor/kept.txt",
        "rm /vendor/kept.txt",
        "mkdir /vendor/folder",
        "mv /work/../vendor/kept.txt /work/taken.txt",
    ] {
        let outcome = guest.exec(&shell::sh(script, &[])).unwrap();
        let stderr = String::from_utf8_lossy(&outcome.stderr);
        assert_ne!(outcome.exit, GuestExit::Code(0), "{script}: {stderr}");
        assert!(
            stderr.contains("Read-only file system"),
            "{script}: {stderr}"
        );
    }
    // The next command sees the grant as the host has it, too.
    let after = guest.exec(&command(&["cat", "/vendor/kept.txt"])).unwrap();
    assert_eq!(after.stdout, b"the host's");
    guest.stop().unwrap();
    assert!(!ro.join("made.txt").exists());
    assert!(!ro.join("folder").exists());
    assert_eq!(
        fs::read_to_string(ro.join("kept.txt")).unwrap(),
        "the host's"
    );
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_later_command_sees_what_an_earlier_one_wrote() {
    let (_dir, rw, _ro, grants) = grants();
    let world = Real.world(grants);
    let root = world.image.clone();
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let first = shell::sh(
        "mkdir -p /work/sub && printf one > /work/sub/a && printf two > /tmp/b && ln -s sub/a /work/link",
        &[],
    );
    assert_eq!(guest.exec(&first).unwrap().exit, GuestExit::Code(0));
    let second = guest
        .exec(&shell::sh("cat /work/link /tmp/b; rm /work/sub/a", &[]))
        .unwrap();
    assert_eq!(second.exit, GuestExit::Code(0));
    assert_eq!(second.stdout, b"onetwo");
    // The environment and the folder a command asks for are its own.
    let mut third = command(&["sh", "-c", "pwd; printf %s \"$GREETING\""]);
    third.dir = Some("/work/sub".into());
    third.env = vec![("GREETING".into(), "it's here".into())];
    let third = guest.exec(&third).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&third.stdout),
        "/work/sub\nit's here"
    );
    guest.stop().unwrap();
    assert!(rw.join("sub").is_dir());
    assert!(!rw.join("sub/a").exists());
    assert_eq!(
        fs::read_link(rw.join("link")).unwrap(),
        PathBuf::from("sub/a")
    );
    assert_eq!(fs::read_to_string(root.join("tmp/b")).unwrap(), "two");
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_turn_sees_the_hosts_edits_refreshed_by_carboy() {
    let (_dir, rw, ro, grants) = grants();
    fs::write(ro.join("notes.txt"), "first").unwrap();
    fs::write(rw.join("main.c"), "int main;").unwrap();
    let world = Real.world(grants);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let read = |guest: &mut Box<dyn poet_sandbox::Guest>, path: &str| {
        let outcome = guest.exec(&command(&["cat", path])).unwrap();
        (
            outcome.exit,
            String::from_utf8_lossy(&outcome.stdout).into_owned(),
        )
    };
    assert_eq!(
        read(&mut guest, "/vendor/notes.txt"),
        (GuestExit::Code(0), "first".into())
    );
    // Between two commands that write nothing, the host edits a read-only grant (in place, the same
    // size), adds a file to it, and edits a file of a read-write grant.
    fs::write(ro.join("notes.txt"), "again").unwrap();
    fs::write(ro.join("added.txt"), "new").unwrap();
    fs::write(rw.join("main.c"), "int main(void) { return 0; }").unwrap();
    assert_eq!(
        read(&mut guest, "/vendor/notes.txt"),
        (GuestExit::Code(0), "again".into())
    );
    assert_eq!(
        read(&mut guest, "/vendor/added.txt"),
        (GuestExit::Code(0), "new".into())
    );
    assert_eq!(
        read(&mut guest, "/work/main.c"),
        (GuestExit::Code(0), "int main(void) { return 0; }".into())
    );
    fs::remove_file(ro.join("added.txt")).unwrap();
    let gone = guest
        .exec(&shell::sh("test -e /vendor/added.txt", &[]))
        .unwrap();
    assert_eq!(gone.exit, GuestExit::Code(1));
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_system_call_belljar_does_not_answer_is_named_by_its_number() {
    let world = Real.world(vec![]);
    let program = world.image.join("usr/local/bin/unknown-call");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, poet_vm_testkit::UNKNOWN_CALL).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    match guest.exec(&command(&["unknown-call"])) {
        Err(error) => {
            assert_eq!(error.code(), ErrorCode::TierUnsupported);
            assert!(
                matches!(
                    error,
                    poet_sandbox::Error::TierUnsupported {
                        feature: TierFeature::SystemCall(1000),
                        ..
                    }
                ),
                "{error}"
            );
        }
        Ok(outcome) => panic!("the program ran: {outcome:?}"),
    }
    let outcome = guest.exec(&shell::exits(0, "still here", "")).unwrap();
    assert_eq!(outcome.stdout, b"still here");
    let usage = guest.stop().unwrap();
    assert!(
        usage.peak_footprint.is_some(),
        "the runner's peak is the guest's"
    );
}

/// db9u's phase 5 on this tier: a command that reads a file of a grant, then waits for its
/// standard input, is kept; a swarm of clones starts from it at once, each in a runner of its own,
/// each going on from the wait with its own input, seeing what the command read and nothing of the
/// host's edit made after the keep. A clone cannot write, and its peak is its own.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_swarm_starts_from_clones_of_a_running_world() {
    use poet_sandbox::{CloneCommand, KeepOutcome};
    let (_dir, rw, _ro, grants) = grants();
    fs::write(rw.join("task.txt"), "warm").unwrap();
    let world = Real.world(grants);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let warm = shell::sh(
        r#"read seen < /work/task.txt; echo "ready $seen"; read line; if { printf x > /work/clone.txt; } 2>/dev/null; then w=wrote; else w=refused; fi; read now < /work/task.txt; echo "got $line $seen $w $now"; exit 3"#,
        &[],
    );
    let source = match guest.keep(&warm).unwrap() {
        KeepOutcome::Kept(source) => source,
        KeepOutcome::Ended(outcome) => panic!("the command was not kept: {outcome:?}"),
    };
    assert_eq!(source.output, b"ready warm\n");
    assert_eq!(source.digest.len(), 64);
    assert!(source.memory > 0);
    // The host edits the grant after the keep: the clones go on from the world as it was kept.
    fs::write(rw.join("task.txt"), "later").unwrap();
    let runs: Vec<_> = (0..3)
        .map(|n| {
            guest
                .start_clone(&source, &CloneCommand::new(format!("task-{n}\n")))
                .unwrap()
        })
        .collect();
    for (n, run) in runs.into_iter().enumerate() {
        let (outcome, usage) = run.wait().unwrap();
        assert_eq!(outcome.exit, GuestExit::Code(3));
        assert_eq!(
            String::from_utf8_lossy(&outcome.stdout),
            format!("got task-{n} warm refused warm\n")
        );
        assert!(
            usage.peak_footprint.is_some(),
            "a clone's runner has its own peak"
        );
    }
    assert!(!rw.join("clone.txt").exists());
    // A command that ends before it waits is not kept, and the guest goes on.
    let ended = guest.keep(&shell::exits(4, "", "")).unwrap();
    assert!(matches!(ended, KeepOutcome::Ended(o) if o.exit == GuestExit::Code(4)));
    let outcome = guest.exec(&shell::exits(0, "still here", "")).unwrap();
    assert_eq!(outcome.stdout, b"still here");
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn writable_clones_have_private_workspace_changes() {
    use poet_sandbox::{Change, CloneCommand, KeepOutcome};
    let (_dir, rw, ro, grants) = grants();
    fs::write(rw.join("old"), "original").unwrap();
    fs::write(rw.join("remove"), "original").unwrap();
    let world = Real.world(grants);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let warm = shell::sh(
        r#"echo start > /work/pre || exit 1
read line
echo "$line" > /work/"$line" || exit 2
echo "$line" > /work/old || exit 3
rm /work/remove || exit 4
if { echo denied > /vendor/bad; } 2>/dev/null; then exit 5; fi
read seen < /work/pre; echo "$line $seen""#,
        &[],
    );
    let KeepOutcome::Kept(source) = guest.keep_writable(&warm).unwrap() else {
        panic!("expected the command to wait");
    };
    let runs: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|name| {
            let run = guest
                .start_clone(&source, &CloneCommand::new(format!("{name}\n")))
                .unwrap();
            (name, run)
        })
        .collect();
    for (name, run) in runs {
        let (out, _, changes) = run.wait_with_changes().unwrap();
        assert_eq!(out.exit, GuestExit::Code(0), "{out:?}");
        assert_eq!(out.stdout, format!("{name} start\n").as_bytes());
        let mut added = vec![Change::file("pre"), Change::file(name)];
        added.sort();
        assert_eq!(changes.added, added);
        assert_eq!(changes.changed, [Change::file("old")]);
        assert_eq!(changes.deleted, [Change::file("remove")]);
    }
    assert_eq!(fs::read(rw.join("old")).unwrap(), b"original");
    assert!(rw.join("remove").exists());
    assert!(!rw.join("pre").exists() && !ro.join("bad").exists());
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn clones_resume_parked_workers_in_both_workspace_modes() {
    use poet_sandbox::{CloneCommand, KeepOutcome};
    use std::os::unix::fs::PermissionsExt;

    let (_dir, _rw, _ro, grants) = grants();
    let world = Real.world(grants);
    let program = world.image.join("usr/local/bin/pause-workers");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, poet_vm_testkit::PAUSE).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    assert!(matches!(
        guest.keep(&command(&["pause-workers", "1", "thread"])),
        Err(poet_sandbox::Error::TierUnsupported {
            feature: TierFeature::Clones,
            ..
        })
    ));
    let pool = command(&["pause-workers", "1", "pool"]);
    for writable in [false, true] {
        let kept = if writable {
            guest.keep_writable(&pool)
        } else {
            guest.keep(&pool)
        };
        let KeepOutcome::Kept(source) = kept.unwrap() else {
            panic!("expected the worker pool to wait");
        };
        assert_eq!(source.output, b"ready 1\n");
        let runs = [1, 3].map(|n| {
            let input = CloneCommand::new(vec![b' '; n]);
            (n, guest.start_clone(&source, &input).unwrap())
        });
        for (n, run) in runs {
            let (out, _, changes) = run.wait_with_changes().unwrap();
            assert_eq!(out.exit, GuestExit::Code(0), "{out:?}");
            assert_eq!(
                out.stdout,
                format!("workers={}\nread {n}\n", 2 * n + 1).as_bytes()
            );
            assert!(changes.added.is_empty());
            assert!(changes.changed.is_empty());
            assert!(changes.deleted.is_empty());
        }
    }
    guest.stop().unwrap();
}

/// A disk, such as a toolchain pack, is its carboy image: the world sees its contents at its guest
/// path, read-only, packed into the world's image with no folder written out (ADR kk9u). A write
/// under it is refused, and the next command sees the disk as it was.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_disk_is_seen_at_its_guest_path_and_takes_no_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("pack");
    fs::create_dir_all(pack.join("bin")).unwrap();
    let hello = pack.join("bin/hello");
    fs::write(&hello, "#!/bin/sh\necho hi from the pack\n").unwrap();
    fs::set_permissions(&hello, fs::Permissions::from_mode(0o755)).unwrap();
    let image = dir.path().join("pack.img");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&pack), &image).unwrap();
    let before = fs::read(&image).unwrap();
    // A disk has its EROFS sidecar beside it, which this machine never reads.
    fs::write(poet_sandbox::sidecar_path(&image), b"").unwrap();
    let world = World {
        disks: vec![poet_sandbox::Disk::of(
            image.clone(),
            "/toolchains/tool".into(),
        )],
        ..Real.world(vec![])
    };
    // The start checks pass only when the guest reports the disk's path as a read-only mount.
    let (mut guest, report) =
        boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    assert!(report
        .mounts
        .iter()
        .any(|m| m.path == "/toolchains/tool" && m.read_only));
    let mut run = command(&["hello"]);
    run.env = vec![("PATH".into(), "/toolchains/tool/bin:/usr/bin:/bin".into())];
    let ran = guest.exec(&run).unwrap();
    assert_eq!(
        ran.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(ran.stdout, b"hi from the pack\n");
    for script in [
        "printf x > /toolchains/tool/new.txt",
        "rm /toolchains/tool/bin/hello",
    ] {
        let write = guest.exec(&shell::sh(script, &[])).unwrap();
        assert_ne!(write.exit, GuestExit::Code(0), "{script} is refused");
    }
    let after = guest
        .exec(&shell::sh("ls /toolchains/tool /toolchains/tool/bin", &[]))
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&after.stdout),
        "/toolchains/tool:\nbin\n\n/toolchains/tool/bin:\nhello\n"
    );
    guest.stop().unwrap();
    assert_eq!(
        fs::read(&image).unwrap(),
        before,
        "the disk's image changed"
    );
}

/// A stand-in HTTP server on this machine's loopback that answers each request with
/// `<prefix><the Authorization header it got>`, and keeps each request's head.
fn stand_in(
    prefix: &'static str,
) -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let received: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let seen = received.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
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
            let body = format!("{prefix}{auth}");
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, received)
}

/// A command's HTTP client goes to the guest's proxy at its loopback, belljar's boundary carries
/// the connection to the relay, and the relay sends an allowed host's request on with the real
/// secret in place of the placeholder, and refuses any other host. Both are decisions.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_command_reaches_an_allowed_host_through_the_relay_and_no_other() {
    use poet_sandbox::{Egress, EgressRules, Host, HostRule, Secret, SecretBinding};
    use poet_sandbox_relay::RelayEgress;

    let (address, _) = stand_in("auth=");
    let folder = tempfile::tempdir().unwrap();
    let host = |name: &str| Host::new(name).unwrap();
    let rules = EgressRules::new(
        vec![HostRule::Name(host("stand-in.test"))],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host("stand-in.test")],
        }],
        vec![Secret::new("TOKEN", "real-secret-value").unwrap()],
    )
    .unwrap();
    let relay = RelayEgress::with_local_resolver(folder.path(), move |name: &str| {
        if name.starts_with("stand-in.test:") {
            Ok(address)
        } else {
            Err(std::io::Error::other("not a stand-in host"))
        }
    })
    .open(&rules)
    .unwrap();
    let world = World {
        relay: Some(relay.address().to_path_buf()),
        trust: relay.trust_anchor(),
        ..Real.world(vec![])
    };
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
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
        "a host not allowed answered"
    );
    // Straight to an address, past the proxy: the boundary refuses anything not on the loopback.
    let direct = guest
        .exec(&command(&[
            "wget",
            "-Y",
            "off",
            "-q",
            "-O",
            "-",
            &format!("http://{address}/"),
        ]))
        .unwrap();
    assert_ne!(
        direct.exit,
        GuestExit::Code(0),
        "the guest reached the host past the relay"
    );
    guest.stop().unwrap();
    let decisions = relay.close().unwrap();
    let seen: Vec<(&str, bool)> = decisions
        .iter()
        .map(|d| (d.host.as_str(), d.allowed))
        .collect();
    assert_eq!(seen, [("stand-in.test", true), ("evil.test", false)]);
}

/// A granted host port is reached at the guest's own 127.0.0.1 and the same port; a port not
/// granted is refused.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_granted_host_port_is_reached_at_the_guests_loopback() {
    use poet_sandbox::Egress;
    use poet_sandbox_relay::RelayEgress;

    let (address, _) = stand_in("hello-port ");
    let port = address.port();
    let folder = tempfile::tempdir().unwrap();
    let link = RelayEgress::new(folder.path()).open_port(port).unwrap();
    let world = World {
        ports: vec![(port, link.address().to_path_buf())],
        ..Real.world(vec![])
    };
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let reached = guest
        .exec(&command(&[
            "wget",
            "-Y",
            "off",
            "-q",
            "-O",
            "-",
            &format!("http://127.0.0.1:{port}/"),
        ]))
        .unwrap();
    assert_eq!(
        reached.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&reached.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&reached.stdout), "hello-port none");
    let other = if port == 65535 { port - 1 } else { port + 1 };
    let refused = guest
        .exec(&command(&[
            "wget",
            "-Y",
            "off",
            "-q",
            "-O",
            "-",
            &format!("http://127.0.0.1:{other}/"),
        ]))
        .unwrap();
    assert_ne!(
        refused.exit,
        GuestExit::Code(0),
        "a port not granted answered"
    );
    guest.stop().unwrap();
    link.close();
}

/// A world's memory and processors hold on the tier: a command is told of them, and one that
/// touches more memory than the world may use is ended by `SIGKILL`, as Linux's out-of-memory
/// killer ends it; the guest's next command runs.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_world_holds_its_commands_to_its_memory_and_tells_them_its_processors() {
    let world = World {
        memory_mib: 128,
        cpus: 1,
        ..Real.world(vec![])
    };
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let told = guest
        .exec(&shell::sh(
            "nproc; while read -r key value rest; do [ \"$key\" = MemTotal: ] && echo \"$key $value\"; done < /proc/meminfo; true",
            &[],
        ))
        .unwrap();
    let text = String::from_utf8_lossy(&told.stdout).into_owned();
    let errors = String::from_utf8_lossy(&told.stderr).into_owned();
    assert_eq!(told.exit, GuestExit::Code(0), "{text}{errors}");
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("1"), "{text}");
    let total_kib: u64 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no total in {text}"));
    assert_eq!(total_kib, 128 << 10, "{text}");
    let hog = guest
        .exec(&command(&[
            "dd",
            "if=/dev/zero",
            "of=/dev/null",
            "bs=256M",
            "count=1",
        ]))
        .unwrap();
    assert_eq!(hog.exit, GuestExit::Signal(9));
    let after = guest.exec(&command(&["echo", "on"])).unwrap();
    assert_eq!(after.stdout, b"on\n");
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_layer_shows_the_callers_folder_under_its_upper_folder_and_takes_the_writes_there() {
    use poet_sandbox::{Overlay, LAYER_UPPER};
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let (lower, layer) = (base.join("project"), base.join("layer"));
    fs::create_dir_all(lower.join("src")).unwrap();
    fs::write(lower.join("src/main.rs"), "fn main() {}").unwrap();
    fs::write(lower.join("old.txt"), "old").unwrap();
    fs::create_dir_all(layer.join(LAYER_UPPER)).unwrap();
    let world = World {
        overlay: Some(Overlay {
            target: "/work".into(),
            lower: "/.ampoule/lower".into(),
            upper: format!("/.ampoule/layer/{LAYER_UPPER}"),
            work: "/.ampoule/layer/work".into(),
            hide: Default::default(),
            seeds: vec![],
        }),
        ..Real.world(vec![
            Grant {
                host: lower.clone(),
                guest: "/.ampoule/lower".into(),
                access: Access::ReadOnly,
            },
            Grant {
                host: layer.clone(),
                guest: "/.ampoule/layer".into(),
                access: Access::ReadWrite,
            },
        ])
    };
    let (mut guest, report) =
        boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    assert!(report
        .mounts
        .iter()
        .any(|mount| mount.path == "/work" && !mount.read_only));
    let first = guest
        .exec(&shell::sh(
            "cat /work/src/main.rs && printf new > /work/new.txt && rm /work/old.txt",
            &[],
        ))
        .unwrap();
    assert_eq!(first.exit, GuestExit::Code(0), "{first:?}");
    assert_eq!(first.stdout, b"fn main() {}");
    let second = guest
        .exec(&shell::sh("ls /work; cat /work/new.txt", &[]))
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&second.stdout), "new.txt\nsrc\nnew");
    guest.stop().unwrap();
    // The caller's folder is never written; the changes are in the upper folder, in overlayfs's
    // form.
    assert_eq!(fs::read_to_string(lower.join("old.txt")).unwrap(), "old");
    assert!(!lower.join("new.txt").exists());
    let upper = layer.join(LAYER_UPPER);
    assert_eq!(fs::read_to_string(upper.join("new.txt")).unwrap(), "new");
    assert_eq!(
        poet_sandbox_upper::classify(&upper.join("old.txt"))
            .unwrap()
            .map(|(kind, _)| kind),
        Some(poet_sandbox_upper::Upper::Whiteout)
    );
}

/// A FIFO made in the world is opened at its path by two processes of the world, and reaches the
/// root folder as a FIFO when the run ends (gap 11 of ADR nbn5, closed in belljar); the guest's
/// usage has the world's own peak memory (gap 10).
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_fifo_made_in_the_world_carries_bytes_and_reaches_the_root_as_a_fifo() {
    use std::os::unix::fs::FileTypeExt;
    let (_dir, _rw, _ro, grants) = grants();
    let world = Real.world(grants);
    let root = world.image.clone();
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let outcome = guest
        .exec(&shell::sh(
            "mkfifo /tmp/pipe && (echo through > /tmp/pipe &) && cat /tmp/pipe",
            &[],
        ))
        .unwrap();
    assert_eq!(
        outcome.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&outcome.stderr)
    );
    assert_eq!(outcome.stdout, b"through\n");
    // The world's own peak memory is reported apart from the runner's (gap 10).
    let usage = guest.stop().unwrap();
    assert!(
        usage.world_peak_memory.is_some_and(|bytes| bytes > 0),
        "{usage:?}"
    );
    assert!(fs::symlink_metadata(root.join("tmp/pipe"))
        .unwrap()
        .file_type()
        .is_fifo());
}

/// A command on a terminal is told its terminal's name, as `tty` prints it (gap 13 of ADR nbn5,
/// closed in belljar).
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_command_on_a_terminal_is_told_its_terminals_name() {
    let (_dir, _rw, _ro, grants) = grants();
    let world = Real.world(grants);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let (_events, receiver) = std::sync::mpsc::channel();
    let mut command = command(&["tty"]);
    command.timeout = Some(std::time::Duration::from_secs(20));
    let outcome = guest.terminal(&command, 24, 80, receiver).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(
        String::from_utf8_lossy(&outcome.stdout).trim(),
        "/dev/pts/0"
    );
    guest.stop().unwrap();
}

/// The image a world's root lies over: a userland pack's image
/// (`~/.chrysopoet/poet-sandbox/toolchains/<digest>/pack.img`), named by `POET_SANDBOX_TEST_ROOT_IMAGE`
/// (or legacy `AMPOULE_TEST_ROOT_IMAGE`).
fn root_image() -> PathBuf {
    std::env::var("POET_SANDBOX_TEST_ROOT_IMAGE")
        .or_else(|_| std::env::var("AMPOULE_TEST_ROOT_IMAGE"))
        .expect("POET_SANDBOX_TEST_ROOT_IMAGE names a userland pack's image")
        .into()
}

/// Slim objects carry intermediate code only. Disabling the linker plugin must fail.
#[test]
#[ignore = "needs macOS on Apple silicon and the GCC userland pack"]
fn the_guest_links_slim_lto_objects_across_translation_units() {
    let mut world = Real.world(vec![]);
    world.memory_mib = 2048;
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let mut build = shell::sh(
        r#"set -eu
cd /tmp
echo 'int twice(int x) { return x * 2; }' > twice.c
echo 'int twice(int); int main(void) { return twice(21) != 42; }' > main.c
for driver in cc c++; do
    "$driver" -O2 -flto=1 -fno-fat-lto-objects -c twice.c main.c
    if "$driver" -fno-lto -fno-use-linker-plugin twice.o main.o -o bad 2>log; then
        exit 1
    fi
    grep -qi 'plugin needed' log || { cat log >&2; exit 2; }
    "$driver" -O2 -flto=1 twice.o main.o -o check
    ./check
    echo "$driver passed"
done"#,
        &[],
    );
    build.timeout = Some(std::time::Duration::from_secs(60));
    let result = guest.exec(&build).unwrap();
    guest.stop().unwrap();
    assert_eq!(
        result.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"cc passed\nc++ passed\n");
}

/// Gate A run 23876 lost the world when file probed for Landlock.
#[test]
#[ignore = "needs macOS on Apple silicon and a userland pack with file and bash"]
fn file_can_inspect_a_guest_binary_and_leave_the_world_running() {
    let world = Real.world(vec![]);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let result = guest.exec(&command(&["file", "/bin/bash"])).unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.exit, GuestExit::Code(0), "{stdout} {stderr}");
    assert!(stdout.contains("ELF"), "{stdout} {stderr}");
    let next = guest.exec(&shell::sh("printf alive", &[])).unwrap();
    assert_eq!(next.stdout, b"alive");
    guest.stop().unwrap();
}

/// A world rooted in an image: the root folder starts empty, the image and a
/// pack are read in place, as shared images, a later command sees an earlier one's writes and
/// removals in the root, and they reach the root folder in overlayfs's form, the image unchanged.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_world_rooted_in_an_image_keeps_its_changes_in_its_root_folder() {
    use std::os::unix::fs::PermissionsExt;
    let image = root_image();
    let before = fs::metadata(&image).unwrap().modified().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pack = dir.path().join("pack");
    fs::create_dir_all(pack.join("bin")).unwrap();
    let hello = pack.join("bin/hello");
    fs::write(&hello, "#!/bin/sh\necho hi from the pack\n").unwrap();
    fs::set_permissions(&hello, fs::Permissions::from_mode(0o755)).unwrap();
    let pack_image = dir.path().join("pack.img");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&pack), &pack_image).unwrap();
    // A disk has its EROFS sidecar beside it, which this machine never reads.
    fs::write(poet_sandbox::sidecar_path(&pack_image), b"").unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("a"), "1").unwrap();
    let world = World {
        image: root.clone(),
        root_image: Some(image.clone()),
        image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
        grants: vec![Grant {
            host: data.clone(),
            guest: "/data".into(),
            access: Access::ReadWrite,
        }],
        memory_mib: 512,
        cpus: 2,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![poet_sandbox::Disk::of(
            pack_image,
            "/toolchains/tool".into(),
        )],
    };
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let first = guest
        .exec(&shell::sh(
            "rm /etc/os-release && mkdir -p /opt/x && printf one > /opt/x/f && printf two > /etc/added",
            &[],
        ))
        .unwrap();
    assert_eq!(
        first.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    // The host's edits in a grant, a new folder among them, are seen by the next command.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(data.join("a"), "2").unwrap();
    fs::create_dir_all(data.join("new/deep")).unwrap();
    fs::write(data.join("new/deep/b"), "3").unwrap();
    let mut second = shell::sh(
        "test ! -e /etc/os-release && cat /opt/x/f /etc/added /data/a /data/new/deep/b && git --version >/dev/null && hello",
        &[],
    );
    second.env = vec![("PATH".into(), "/toolchains/tool/bin:/usr/bin:/bin".into())];
    let second = guest.exec(&second).unwrap();
    assert_eq!(
        second.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(second.stdout, b"onetwo23hi from the pack\n");
    guest.stop().unwrap();
    assert_eq!(fs::read_to_string(root.join("etc/added")).unwrap(), "two");
    assert_eq!(fs::read_to_string(root.join("opt/x/f")).unwrap(), "one");
    assert!(matches!(
        poet_sandbox_upper::classify(&root.join("etc/os-release")).unwrap(),
        Some((poet_sandbox_upper::Upper::Whiteout, _))
    ));
    assert!(!root.join("usr").exists(), "the image is not copied out");
    assert_eq!(fs::metadata(&image).unwrap().modified().unwrap(), before);
}

/// A session tree on real guests: the session's own command reaches an allowed host through the
/// relay; a fork of a command the session kept answers the call it predicted from the world as it
/// was kept, its write refused and the host out of its reach, and the relay records no decision
/// for it; a fork whose call is not the real one is stopped and gives nothing.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_fork_answers_its_predicted_call_with_no_network_and_a_missed_fork_gives_nothing() {
    use poet_sandbox::{
        Adoption, EgressRules, ForkRequest, Host, HostRule, KeepOutcome, Miss, Request, RootImage,
        Sandbox,
    };
    use poet_sandbox_clone::DiskCloner;
    use poet_sandbox_relay::RelayEgress;

    let (address, received) = stand_in("hello ");
    let dir = tempfile::tempdir().unwrap();
    let place = fs::canonicalize(dir.path()).unwrap();
    let (project, copies, relays) = (place.join("project"), place.join("copies"), place.join("r"));
    for folder in [&project, &copies, &relays] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(project.join("task.txt"), "kept").unwrap();
    let egress = RelayEgress::with_local_resolver(&relays, move |name: &str| {
        if name.starts_with("stand-in.test:") {
            Ok(address)
        } else {
            Err(std::io::Error::other("not a stand-in host"))
        }
    });
    let cloner = DiskCloner::new(&copies);
    let machine = Real.machine();
    let sandbox = Sandbox::new(&cloner, &*machine, &egress, Real.expected_build());
    let mut session = sandbox
        .open(Request {
            source: project.clone(),
            grants: vec![],
            rules: EgressRules::new(
                vec![HostRule::Name(Host::new("stand-in.test").unwrap())],
                vec![],
                vec![],
            )
            .unwrap(),
            memory_mib: 512,
            cpus: 2,
            review: vec![],
            skip: vec![],
            skip_ignored: false,
            toolchains: vec![],
            ports: vec![],
            proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
            sockets: vec![],
            terminal: false,
            layer: false,
            seeds: vec![],
            root_image: RootImage {
                image: root_image(),
                image_digest: "0".repeat(64),
            },
        })
        .unwrap();
    let reached = session
        .exec(command(&[
            "wget",
            "-q",
            "-O",
            "-",
            "http://stand-in.test/session",
        ]))
        .unwrap();
    assert_eq!(
        reached.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&reached.stderr)
    );
    assert_eq!(reached.stdout, b"hello none");
    let tool = shell::sh(
        r#"read seen < /work/task.txt; echo ready; read call; if wget -q -t 1 -O - "http://stand-in.test/$call" >/dev/null 2>&1; then n=reached; else n=refused; fi; if { printf x > /work/fork.txt; } 2>/dev/null; then w=wrote; else w=refused; fi; echo "$call $seen $n $w""#,
        &[],
    );
    let KeepOutcome::Kept(source) = session.keep(tool).unwrap() else {
        panic!("the command was not kept");
    };
    let hit = session.fork(&source, ForkRequest::new("fetch\n")).unwrap();
    use poet_sandbox::prediction::{Effect, Evidence, Pending};
    let read = Evidence {
        grant: 1,
        inputs: [("task.txt".into(), 1)].into(),
    };
    let pending = Pending::start(
        &mut session,
        &source,
        ForkRequest::new("fetch\n"),
        Effect::Read,
        |_| Some(read.clone()),
    )
    .unwrap()
    .unwrap();
    assert!(pending
        .adopt(b"fetch\n", Effect::Read, |_| None)
        .unwrap()
        .is_none());
    let miss = session.fork(&source, ForkRequest::new("other\n")).unwrap();
    assert_eq!(session.forks(), [hit, miss]);
    assert_eq!(
        session.adopt(miss, b"fetch\n").unwrap(),
        Adoption::Missed(Miss::Call)
    );
    let Adoption::Matched(end) = session.adopt(hit, b"fetch\n").unwrap() else {
        panic!("the fork's call was the real one");
    };
    assert_eq!(
        end.outcome.exit,
        GuestExit::Code(0),
        "{}",
        String::from_utf8_lossy(&end.outcome.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&end.outcome.stdout),
        "fetch kept refused refused\n"
    );
    assert_eq!(
        end.receipt.clone_of.as_deref(),
        Some(source.digest.as_str())
    );
    assert!(session.forks().is_empty());
    let decisions: Vec<(String, bool)> = session
        .decisions()
        .into_iter()
        .map(|d| (d.host.as_str().to_string(), d.allowed))
        .collect();
    assert_eq!(decisions, [("stand-in.test".to_string(), true)]);
    assert_eq!(received.lock().unwrap().len(), 1, "a fork reached the host");
    let run = session.finish().unwrap();
    assert!(run.receipt.changeset.is_empty(), "a fork wrote to the copy");
    assert!(!project.join("fork.txt").exists());
}

#[test]
#[ignore = "needs a signed guest and the userland pack"]
fn cancellation_after_a_private_write_stops_the_world_and_returns_no_grant() {
    use poet_sandbox::completion::{Cleanup, Operation, Outcome};
    use poet_sandbox::{OutputSink, Request, RootImage, Sandbox};
    use poet_sandbox_clone::DiskCloner;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let place = fs::canonicalize(dir.path()).unwrap();
    let copies = place.join("copies");
    let project = place.join("project");
    fs::create_dir(&copies).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("notes"), "host").unwrap();
    let cloner = DiskCloner::new(&copies);
    let machine = Real.machine();
    let relay = poet_sandbox_testkit::FakeEgress::default();
    let sandbox = Sandbox::new(&cloner, &*machine, &relay, Real.expected_build());
    let request = Request {
        source: project.clone(),
        grants: vec![],
        rules: Default::default(),
        memory_mib: 512,
        cpus: 2,
        review: vec![],
        skip: vec![],
        skip_ignored: false,
        toolchains: vec![],
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        terminal: false,
        layer: false,
        seeds: vec![],
        root_image: RootImage {
            image: root_image(),
            image_digest: "0".repeat(64),
        },
    };
    let flag = Arc::new(AtomicBool::new(false));
    let mut command = shell::sh(
        "set -e; echo private > notes; sleep 60 & echo ready; wait",
        &[],
    );
    command.timeout = Some(std::time::Duration::from_secs(10));
    command.interrupted = Some(flag.clone());
    command.output = Some(OutputSink::new(move |_, data| {
        if data.starts_with(b"ready") {
            flag.store(true, Ordering::SeqCst);
        }
    }));
    let (operation, view) = Operation::new(51, 9);
    let report = operation.run(&sandbox, request, command, || {});
    assert_eq!(report.outcome, Outcome::Exited(GuestExit::Interrupted));
    assert!(report.cancelled);
    assert_eq!(report.cleanup, Cleanup::Removed);
    assert_eq!(view.report(), Some(report));
    assert!(report.usage.is_some());
    assert_eq!(fs::read(project.join("notes")).unwrap(), b"host");
    assert_eq!(fs::read_dir(copies).unwrap().count(), 0);
}

/// A clone whose interrupted flag is set is stopped, and its wait says so: how a session discards
/// a fork. The guest goes on.
#[test]
#[ignore = "needs macOS on Apple silicon, a userland pack's image and the hypervisor entitlement"]
fn a_clone_is_stopped_when_its_interrupted_flag_is_set() {
    use poet_sandbox::{CloneCommand, KeepOutcome};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let world = Real.world(vec![]);
    let (mut guest, _) = boot_checked(&*Real.machine(), &world, &Real.expected_build()).unwrap();
    let waits = shell::sh("echo ready; read line; sleep 60; echo late", &[]);
    let KeepOutcome::Kept(source) = guest.keep(&waits).unwrap() else {
        panic!("the command was not kept");
    };
    let interrupted = Arc::new(AtomicBool::new(false));
    let run = guest
        .start_clone(
            &source,
            &CloneCommand {
                interrupted: Some(interrupted.clone()),
                ..CloneCommand::new("go\n")
            },
        )
        .unwrap();
    interrupted.store(true, Ordering::SeqCst);
    let (outcome, _) = run.wait().unwrap();
    assert_eq!(outcome.exit, GuestExit::Interrupted);
    assert!(!String::from_utf8_lossy(&outcome.stdout).contains("late"));
    let after = guest.exec(&shell::exits(0, "still here", "")).unwrap();
    assert_eq!(after.stdout, b"still here");
    guest.stop().unwrap();
}

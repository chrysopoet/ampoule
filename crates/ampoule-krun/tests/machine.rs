//! The machine contract against real microVMs. They need a Mac with libkrun installed, the image
//! built by `image/build`, and the hypervisor entitlement, so they are ignored by default:
//!
//! ```sh
//! AMPOULE_TEST_IMAGE=~/.chrysopoet/ampoule/images/<digest>/rootfs cargo test -p ampoule-krun -- --ignored
//! ```
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use ampoule_krun::KrunMachine;
use ampoule_process::System;
use ampoule_sandbox::{Access, ErrorCode, Grant, GuestCommand, GuestExit, Machine, World};
use ampoule_testkit::machine_contract::{command, Subject};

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
        .args(["-c", "-R", &source])
        .arg(&to)
        .status()
        .unwrap();
    assert!(cloned.success(), "the image could not be cloned");
    to
}

struct Real;

fn sh(script: &str, args: &[&str]) -> GuestCommand {
    let mut words = vec!["sh", "-c", script, "sh"];
    words.extend_from_slice(args);
    command(&words)
}

impl Subject for Real {
    fn machine(&self) -> Box<dyn Machine> {
        Box::new(KrunMachine::new(Box::<System>::default(), runner()))
    }
    fn expected_build(&self) -> String {
        ampoule_agent_build()
    }
    fn world(&self, grants: Vec<Grant>) -> World {
        World {
            image: image(),
            grants,
            memory_mib: 512,
            cpus: 2,
            relay: None,
        }
    }
    fn exits(&self, code: i32, stdout: &str, stderr: &str) -> GuestCommand {
        sh(
            r#"printf %s "$1"; printf %s "$2" >&2; exit "$3""#,
            &[stdout, stderr, &code.to_string()],
        )
    }
    fn missing(&self) -> GuestCommand {
        command(&["/nonexistent/program"])
    }
    fn writes(&self, path: &str, text: &str) -> GuestCommand {
        sh(r#"printf %s "$1" > "$2""#, &[text, path])
    }
    fn reads(&self, path: &str) -> GuestCommand {
        command(&["cat", path])
    }
    fn floods(&self, bytes: usize) -> GuestCommand {
        sh(
            r#"head -c "$1" /dev/zero | tr '\0' x"#,
            &[&bytes.to_string()],
        )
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
    let mut guest =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let report = guest.check().unwrap();
    assert!(report.interfaces.is_empty());
    assert!(report.mounts.is_empty());
    let outcome = guest.exec(&command(&["ls", "/sys/class/net"])).unwrap();
    assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "lo");
    guest.stop().unwrap();
}

#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn a_guest_killed_under_a_command_is_lost() {
    let machine = Real.machine();
    let world = Real.world(vec![]);
    let mut guest =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    // The guest powers itself off in the middle of a command.
    let outcome = guest.exec(&command(&[
        "sh",
        "-c",
        "echo before; poweroff -f; sleep 30",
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
        ..Real.world(vec![])
    };
    let mut guest =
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
    let mut guest =
        ampoule_sandbox::boot_checked(&*machine, &world, &Real.expected_build()).unwrap();
    let mut pwd = command(&["pwd"]);
    pwd.dir = Some("/tmp".to_string());
    let outcome = guest.exec(&pwd).unwrap();
    assert_eq!(outcome.exit, GuestExit::Code(0));
    assert_eq!(String::from_utf8_lossy(&outcome.stdout).trim(), "/tmp");
    guest.stop().unwrap();
    let _ = Access::ReadOnly;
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
        vec![host("stand-in.test")],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host("stand-in.test")],
        }],
        vec![Secret::new("TOKEN", "real-secret-value").unwrap()],
    )
    .unwrap();
    let relay = RelayEgress::with_resolver(folder.path(), move |name: &str| {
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
        ..Real.world(vec![])
    };
    let mut guest =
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
                path: "/data".into(),
                allowed: true,
                substitutions: 1,
            },
            Decision {
                host: "evil.test".into(),
                path: "/".into(),
                allowed: false,
                substitutions: 0,
            },
        ]
    );
    let stand_in_saw = received.lock().unwrap();
    assert_eq!(stand_in_saw.len(), 1, "only the allowed host was contacted");
    assert!(stand_in_saw[0].contains("Authorization: Bearer real-secret-value"));
}

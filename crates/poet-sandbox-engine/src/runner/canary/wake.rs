//! A paused client receives only a placeholder. Every wake rechecks host authority.
use super::{contains, Loopback, MARKER};
use crate::wake::dispatch;
use poet_sandbox::{
    ChecksRecord, CommandRecord, Egress, EgressRules, GuestExit, Host, HostRule, Receipt, Secret,
    SecretBinding,
};
use poet_sandbox_relay::RelayEgress;
use poet_vm::{Platform, World};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

fn serve(listener: TcpListener) {
    let (mut stream, _) = listener.accept().expect("local request");
    let mut verified = false;
    for line in BufReader::new(&stream).lines() {
        let line = line.expect("request line");
        if line.is_empty() {
            break;
        }
        verified |= line == format!("Authorization: Bearer {MARKER}");
    }
    assert!(verified);
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nverified")
        .expect("fixed reply");
}

fn check_receipt(
    rules: &EgressRules,
    decisions: Vec<poet_sandbox::Decision>,
    image_digest: String,
    parent: String,
) {
    let receipt = Receipt {
        image_digest,
        grants: vec![],
        hosts: rules.hosts().to_vec(),
        bindings: rules.bindings().to_vec(),
        decisions,
        changeset: Default::default(),
        ignored: Default::default(),
        toolchains: vec![],
        ports: vec![],
        sockets: vec![],
        checks: ChecksRecord {
            build: crate::build(),
            interfaces: vec![],
            mounts: vec![],
        },
        commands: vec![CommandRecord {
            argv: vec!["probe".into(), "wake".into()],
            exit: GuestExit::Code(0),
        }],
        policy: None,
        applied: vec![],
        discarded: vec![],
        clone_of: Some(parent),
        seeds: vec![],
    };
    let store = poet_sandbox_testkit::FakeSecretStore::default();
    let key = poet_sandbox_receipt::ReceiptKey::load_or_create(&store, "wake").expect("test key");
    let json = poet_sandbox_receipt::receipt_json(&receipt, &key).expect("receipt");
    let signature = key.sign(&json).expect("test signature");
    let signed = serde_json::json!({"receipt": json, "signature": signature});
    poet_sandbox_receipt::verify(&signed).expect("valid receipt");
    assert!(!contains(signed.to_string().as_bytes()));
}

fn grant(host: &Host) -> EgressRules {
    EgressRules::new(
        vec![HostRule::Name(host.clone())],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host.clone()],
        }],
        vec![Secret::new("TOKEN", MARKER).expect("synthetic value")],
    )
    .expect("rules")
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for byte in bytes {
        write!(text, "{byte:02x}").expect("hex");
    }
    text
}

#[test]
#[ignore = "requires a signed test and the static wake client"]
fn check_before_clone() {
    let dir = tempfile::tempdir().expect("scratch");
    let image = dir.path().join("disk");
    let state = dir.path().join("paused");
    let client = std::env::var_os("POET_SANDBOX_TEST_CLIENT").expect("client");
    let disk = poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(Path::new(&client)), &image)
        .expect("disk");
    let parent = World::at(b"/probe".to_vec())
        .args(vec![b"probe".to_vec(), b"wake".to_vec()])
        .image(&image)
        // A clone inherits the port flag only. The parent has no allowed links.
        .boundary(Loopback { links: vec![] });
    let mut vm = poet_vm_hvf::HvfPlatform::new().expect("signed test");
    let saved = vm.snapshot(&parent, &state).expect("snapshot");
    assert!(saved.output.is_empty());
    let bytes = std::fs::read(&state).expect("snapshot bytes");
    let placeholder = b"poet-sandbox-placeholder-TOKEN";
    assert!(bytes.windows(placeholder.len()).any(|s| s == placeholder));
    assert!(!contains(&bytes));
    assert!(!contains(&std::fs::read(&image).expect("disk bytes")));

    let host = Host::new("stand-in.test").expect("host");
    let later = Instant::now() + Duration::from_secs(60);
    let other = Host::new("other.test").expect("other");
    let expired = (Instant::now(), grant(&host));
    let narrowed = (later, grant(&other));
    for denied in [expired, narrowed] {
        assert!(dispatch(&host, "TOKEN", || Some(denied), |_| panic!("clone started")).is_none());
    }
    let child = World::clone_of(&state).image(&image);
    let start = Instant::now();
    let empty = vm.run(&child.clone().input(vec![0])).expect("clone only");
    let clone_us = start.elapsed().as_micros();
    assert_eq!(empty.status, 0);
    assert!(empty.output.is_empty());

    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    let address = listener.local_addr().expect("address");
    let server = std::thread::spawn(move || serve(listener));
    let start = Instant::now();
    let (rules, relay, result) = dispatch(
        &host,
        "TOKEN",
        || Some((later, grant(&host))),
        |rules| {
            let relay = RelayEgress::with_local_resolver(dir.path(), move |name: &str| {
                if name == "stand-in.test:80" {
                    Ok(address)
                } else {
                    Err(std::io::Error::other("unexpected destination"))
                }
            })
            .open(&rules)
            .expect("fresh relay");
            let run = child.input(vec![1]).boundary(Loopback {
                links: vec![(8080, relay.address().to_owned())],
            });
            let result = vm.run(&run).expect("authorized clone");
            (rules, relay, result)
        },
    )
    .expect("active binding");
    let wake_us = start.elapsed().as_micros();
    assert_eq!(
        result.status,
        0,
        "{}",
        String::from_utf8_lossy(&result.output)
    );
    assert!(result.output.starts_with(b"HTTP/1.1 200"));
    assert!(result.output.ends_with(b"verified"));
    assert!(!contains(&result.output));
    server.join().expect("verified request");
    let decisions = relay.close().expect("closed");
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].substitutions, 1);
    check_receipt(&rules, decisions, hex(&disk.digest), hex(&saved.digest));
    assert_eq!(std::fs::read(state).expect("parent intact"), bytes);
    println!("WAKE {clone_us} {wake_us}");
}

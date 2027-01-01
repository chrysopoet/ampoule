//! Scan only this test's synthetic client image and paused guest.
use super::Loopback;
use poet_sandbox::{Egress, EgressRules, Host, HostRule, Secret, SecretBinding};
use poet_sandbox_relay::RelayEgress;
use poet_vm::{Platform, World};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;

const MARKER: &str = "synthetic-ampoule-credential-71f03c228e";

mod wake;

fn contains(bytes: &[u8]) -> bool {
    bytes.windows(MARKER.len()).any(|s| s == MARKER.as_bytes())
}

fn scan(reflect: bool) {
    let dir = tempfile::tempdir().expect("scratch directory");
    let folder = dir.path();
    let listener = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
    let address = listener.local_addr().expect("bound address");
    let host = Host::new("stand-in.test").expect("test host");
    let rules = EgressRules::new(
        vec![HostRule::Name(host.clone())],
        vec![SecretBinding {
            name: "TOKEN".into(),
            hosts: vec![host],
        }],
        vec![Secret::new("TOKEN", MARKER).expect("synthetic value")],
    )
    .expect("fixture rules");
    let relay = RelayEgress::with_local_resolver(folder, move |name: &str| {
        if name == "stand-in.test:80" {
            Ok(address)
        } else {
            Err(std::io::Error::other("unexpected destination"))
        }
    })
    .open(&rules)
    .expect("local relay");
    let server = std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().expect("local client");
        let mut verified = false;
        for line in BufReader::new(&connection).lines() {
            let line = line.expect("request line");
            if line.is_empty() {
                break;
            }
            verified |= line == format!("Authorization: Bearer {MARKER}");
        }
        assert!(verified);
        let body = if reflect {
            format!("{MARKER} verified")
        } else {
            "verified".to_owned()
        };
        write!(
            connection,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .expect("stand-in response");
    });

    let client = std::env::var_os("POET_SANDBOX_TEST_CLIENT").expect("compiled client folder");
    let image = folder.join("disk");
    poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(Path::new(&client)), &image)
        .expect("test image");
    let world = World::at(b"/probe".to_vec())
        .args(vec![b"probe".to_vec()])
        .image(&image)
        .boundary(Loopback {
            links: vec![(8080, relay.address().to_owned())],
        });
    let state = folder.join("paused");
    let snapshot = poet_vm_hvf::HvfPlatform::new()
        .expect("signed VM")
        .snapshot(&world, &state)
        .expect("paused snapshot");
    server.join().expect("stand-in verified");
    let decisions = relay.close().expect("relay closed");
    assert_eq!(decisions.len(), 1);
    assert_eq!(snapshot.output, b"received\n");
    assert!(!contains(&std::fs::read(image).expect("read disk")));
    assert_eq!(
        contains(&std::fs::read(state).expect("read snapshot")),
        reflect
    );
}

#[test]
#[ignore = "needs a signed test binary and the static guest client"]
fn marker_stays_out_of_the_paused_guest() {
    scan(false);
}

#[test]
#[ignore = "needs a signed test binary and the static guest client"]
fn a_reflected_marker_is_detected_in_the_paused_guest() {
    scan(true);
}

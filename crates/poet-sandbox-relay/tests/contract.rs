//! The relay against the contract every `Egress` passes, the same cases as the fake's. Requests for
//! the allowed host go to a stand-in on this machine, which answers `200` to each.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};

use poet_sandbox::Egress;
use poet_sandbox_relay::RelayEgress;

/// A stand-in host that answers every request with `200`, for as long as the tests run.
fn stand_in() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        }
    });
    address
}

struct Real;

impl poet_sandbox_testkit::egress_contract::Subject for Real {
    fn egress(&self) -> Box<dyn Egress> {
        let address = stand_in();
        // The folder of the relay's sockets stays for the test process's life.
        let folder = tempfile::tempdir().unwrap().keep();
        Box::new(RelayEgress::with_local_resolver(
            folder,
            move |name: &str| {
                if name.starts_with(poet_sandbox_testkit::egress_contract::ALLOWED) {
                    Ok(address)
                } else {
                    Err(std::io::Error::other("not the stand-in's name"))
                }
            },
        ))
    }

    fn failing(&self) -> Box<dyn Egress> {
        // A folder for the sockets inside a file cannot be made.
        let file = tempfile::NamedTempFile::new()
            .unwrap()
            .into_temp_path()
            .keep()
            .unwrap();
        Box::new(RelayEgress::new(file.join("relays")))
    }
}

poet_sandbox_testkit::egress_contract!(Real);

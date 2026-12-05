//! A probe for the tests of the Linux engine sandbox (ADR 0018): run as the engine, it tries each
//! access its arguments name and prints one line for each, `NAME: allowed` or `NAME: denied`, on
//! standard error, then `done`, and waits until it is stopped.
//!
//! ```text
//! probe read:PATH write:PATH connect:PORT udp listen:PORT ...
//! ```

use std::io::Write;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

fn main() {
    let mut out = std::io::stderr();
    for probe in std::env::args().skip(1) {
        let (kind, value) = probe.split_once(':').unwrap_or((probe.as_str(), ""));
        let allowed = match kind {
            "read" => std::fs::read(value).is_ok(),
            "list" => std::fs::read_dir(value).is_ok(),
            "write" => std::fs::write(value, "written").is_ok(),
            "connect" => TcpStream::connect_timeout(
                &format!("127.0.0.1:{value}").parse().unwrap(),
                Duration::from_secs(2),
            )
            .is_ok(),
            "udp" => UdpSocket::bind("127.0.0.1:0").is_ok(),
            "listen" => match TcpListener::bind(format!("127.0.0.1:{value}")) {
                Ok(listener) => {
                    std::mem::forget(listener);
                    true
                }
                Err(_) => false,
            },
            _ => false,
        };
        let _ = writeln!(
            out,
            "{probe}: {}",
            if allowed { "allowed" } else { "denied" }
        );
    }
    let _ = writeln!(out, "done");
    std::thread::sleep(Duration::from_secs(30));
}

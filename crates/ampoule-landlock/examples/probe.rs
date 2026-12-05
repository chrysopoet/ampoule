//! A probe for the tests of the Linux native sandbox (ADR 0018, ADR 0022): run as the program, it
//! tries each access its arguments name and prints one line for each, `NAME: allowed` or
//! `NAME: denied`, on standard error, then `done`, and waits until it is stopped. `device` opens a
//! device to read and write, or lists it when it is a folder, such as `/dev/dri`.
//!
//! ```text
//! probe read:PATH write:PATH list:PATH device:PATH connect:PORT udp listen:PORT ...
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
            "device" => device(value),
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

/// Whether the device at `path` opens to read and write, or lists when it is a folder.
pub fn device(path: &str) -> bool {
    if std::path::Path::new(path).is_dir() {
        std::fs::read_dir(path).is_ok()
    } else {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .is_ok()
    }
}

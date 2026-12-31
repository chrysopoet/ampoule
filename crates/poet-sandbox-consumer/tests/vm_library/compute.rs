//! A host service owns its operation budget and can revoke it independently of the link.
use super::{composed, GuestCommand, Source};
use poet_sandbox::GuestExit;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

struct Service {
    remaining: u32,
    revoked: bool,
}

impl Service {
    fn sum(&mut self, n: u32) -> Result<u32, &'static str> {
        if self.revoked {
            return Err("revoked");
        }
        if !(1..=16).contains(&n) {
            return Err("invalid");
        }
        self.remaining = self.remaining.checked_sub(n).ok_or("budget")?;
        Ok((1..=n).sum())
    }

    fn reply(&mut self, listener: &TcpListener) {
        let end = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, peer)) => {
                    assert!(peer.ip().is_loopback());
                    break stream;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("missing guest call: {e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = String::new();
        let mut reader = BufReader::new((&stream).take(4096));
        reader.read_line(&mut request).unwrap();
        let n = request
            .split_whitespace()
            .nth(1)
            .unwrap()
            .strip_prefix("/sum/")
            .unwrap()
            .parse()
            .unwrap();
        for line in reader.lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        let body = self.sum(n).map_or_else(String::from, |v| v.to_string());
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

#[test]
fn refusal_spends_nothing() {
    let mut service = Service {
        remaining: 4,
        revoked: false,
    };
    assert_eq!(service.sum(u32::MAX), Err("invalid"));
    assert_eq!(service.sum(3), Ok(6));
    assert_eq!(service.sum(2), Err("budget"));
    service.revoked = true;
    assert_eq!(service.sum(1), Err("revoked"));
    assert_eq!(service.remaining, 1);
}

#[test]
#[ignore = "signed macOS runner and userland pack"]
fn loopback_compute() {
    let scratch = tempfile::tempdir().unwrap();
    let (vm, project, _) = composed(scratch.path());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let open = |grant| {
        let mut file = poet_sandbox_policy::default_file(2);
        if grant {
            file.ports.push(address.to_string());
        }
        let prepared = vm
            .prepare(&project, file, &Source::Default, &|_| {})
            .unwrap();
        vm.open(prepared).unwrap()
    };
    let request = |n| {
        let url = format!("http://{address}/sum/{n}");
        let mut command = GuestCommand::new(["wget", "-Y", "off", "-q", "-O", "-", &url]);
        command.timeout = Some(Duration::from_secs(4));
        command
    };
    let denied = || {
        let mut guest = open(false);
        let reply = guest.session().exec(request(3)).unwrap();
        assert!(matches!(reply.exit, GuestExit::Code(code) if code != 0));
        assert!(reply.stdout.is_empty());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(guest.finish().unwrap().receipt.ports.is_empty());
    };
    denied();
    let mut guest = open(true);
    let mut service = Service {
        remaining: 4,
        revoked: false,
    };
    for (n, expected) in [(3, "6"), (2, "budget"), (1, "revoked")] {
        service.revoked = n == 1;
        std::thread::scope(|scope| {
            scope.spawn(|| service.reply(&listener));
            let reply = guest.session().exec(request(n)).unwrap();
            assert_eq!(reply.exit, GuestExit::Code(0), "{reply:?}");
            assert_eq!(reply.stdout, expected.as_bytes());
        });
    }
    assert_eq!(service.remaining, 1);
    assert_eq!(guest.finish().unwrap().receipt.ports, [address.port()]);
    denied();
    drop(listener);
    assert!(TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_err());
}

//! The contract of the [`Egress`] and [`Relay`] ports: the cases every adapter passes, the fake and
//! the real relay alike. An adapter describes how to make an egress with a [`Subject`], and
//! [`crate::egress_contract!`] turns every case into a test. The cases send plain HTTP requests to
//! the relay's Unix socket, as a guest's forwarder does, so they run on Unix only.

use ampoule_sandbox::{Egress, EgressRules, ErrorCode, Host};

/// The host the cases' rules allow. An adapter's egress must carry a request for it to something that
/// answers `200`: the fake answers itself, a real relay is pointed at a stand-in.
pub const ALLOWED: &str = "allowed.test";

/// A host the cases' rules do not allow.
pub const REFUSED: &str = "refused.test";

/// How to make, for one adapter, the egresses the cases need.
pub trait Subject {
    /// An egress that can listen, and carries a request for [`ALLOWED`] to something that answers
    /// `200`.
    fn egress(&self) -> Box<dyn Egress>;
    /// An egress that cannot listen.
    fn failing(&self) -> Box<dyn Egress>;
}

/// Writes one `#[test]` for each case of the contract, in a module `egress_contract`, for the subject
/// that the expression makes. The expression is evaluated in the calling module.
#[macro_export]
macro_rules! egress_contract {
    ($subject:expr) => {
        mod egress_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::egress_contract::Subject {
                $subject
            }

            $crate::egress_contract!(@cases
                a_relay_with_no_requests_closes_with_no_decisions
                an_allowed_host_is_answered_and_recorded
                a_host_that_is_not_allowed_is_refused_and_recorded
                the_decisions_while_open_are_the_ones_close_returns
                an_egress_that_cannot_listen_fails_with_its_code
                a_port_link_carries_bytes_to_the_host_port_and_back
                a_socket_link_carries_bytes_to_the_host_socket_and_back
            );
        }
    };
    (@cases $($case:ident)+) => {
        $(
            #[test]
            fn $case() {
                $crate::egress_contract::$case(&subject());
            }
        )+
    };
}

fn rules() -> EgressRules {
    EgressRules::new(
        vec![ampoule_sandbox::HostRule::Name(Host::new(ALLOWED).unwrap())],
        vec![],
        vec![],
    )
    .unwrap()
}

/// Sends a plain HTTP request for `host` to the relay at `address`, as a guest's forwarder does, and
/// returns the status code and the body.
#[cfg(unix)]
fn ask(address: &std::path::Path, host: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(address).expect("the relay listens");
    let request = format!("GET /data?q=1 HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let status = answer
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("a status line");
    let body = answer.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (status, body)
}

/// A relay that took no request closes with no decision.
pub fn a_relay_with_no_requests_closes_with_no_decisions(subject: &dyn Subject) {
    let relay = subject.egress().open(&rules()).expect("it opens");
    assert!(relay.decisions().is_empty());
    assert!(relay.close().expect("it closes").is_empty());
}

/// A request for an allowed host is carried, and recorded as allowed, with its path and no query.
#[cfg(unix)]
pub fn an_allowed_host_is_answered_and_recorded(subject: &dyn Subject) {
    let relay = subject.egress().open(&rules()).expect("it opens");
    let (status, _) = ask(relay.address(), ALLOWED);
    assert_eq!(status, 200);
    let decisions = relay.close().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].host, ALLOWED);
    assert_eq!(decisions[0].path, "/data");
    assert!(decisions[0].allowed);
}

/// A request for a host the rules do not allow is refused with `403` and `egress_denied`, and
/// recorded as denied.
#[cfg(unix)]
pub fn a_host_that_is_not_allowed_is_refused_and_recorded(subject: &dyn Subject) {
    let relay = subject.egress().open(&rules()).expect("it opens");
    let (status, body) = ask(relay.address(), REFUSED);
    assert_eq!(status, 403);
    assert!(body.contains("\"code\":\"egress_denied\""), "{body}");
    assert!(body.contains(REFUSED), "{body}");
    // The line that would allow it: the policy's hosts, then this one (ADR 0028).
    // In the JSON body the line's quotes are escaped.
    assert!(body.contains("\"policy_line\":\"hosts = ["), "{body}");
    assert!(body.contains(&format!("\\\"{REFUSED}\\\"]\"")), "{body}");
    let decisions = relay.close().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].host, REFUSED);
    assert!(!decisions[0].allowed);
}

/// What `decisions` says while the relay is open is what `close` returns, in the same order.
#[cfg(unix)]
pub fn the_decisions_while_open_are_the_ones_close_returns(subject: &dyn Subject) {
    let relay = subject.egress().open(&rules()).expect("it opens");
    ask(relay.address(), REFUSED);
    ask(relay.address(), ALLOWED);
    let seen = relay.decisions();
    assert_eq!(
        seen.iter().map(|d| d.allowed).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(relay.close().unwrap(), seen);
}

/// Without Unix sockets the cases that send requests have nothing to send to.
#[cfg(not(unix))]
pub fn an_allowed_host_is_answered_and_recorded(_subject: &dyn Subject) {}
/// Without Unix sockets the cases that send requests have nothing to send to.
#[cfg(not(unix))]
pub fn a_host_that_is_not_allowed_is_refused_and_recorded(_subject: &dyn Subject) {}
/// Without Unix sockets the cases that send requests have nothing to send to.
#[cfg(not(unix))]
pub fn the_decisions_while_open_are_the_ones_close_returns(_subject: &dyn Subject) {}

/// An egress that cannot listen fails with `egress_failed`.
pub fn an_egress_that_cannot_listen_fails_with_its_code(subject: &dyn Subject) {
    match subject.failing().open(&rules()) {
        Err(error) => assert_eq!(error.code(), ErrorCode::EgressFailed),
        Ok(_) => panic!("an egress that cannot listen opened"),
    }
}

/// A link to a host port carries what is written to its socket to that port on `127.0.0.1`, and
/// the answer back (ADR 0034).
#[cfg(unix)]
pub fn a_port_link_carries_bytes_to_the_host_port_and_back(subject: &dyn Subject) {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let echo = std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        let mut asked = [0u8; 4];
        connection.read_exact(&mut asked).unwrap();
        connection.write_all(&asked).unwrap();
    });
    let link = subject.egress().open_port(port).expect("it opens");
    let mut client = std::os::unix::net::UnixStream::connect(link.address()).unwrap();
    client.write_all(b"ping").unwrap();
    let mut answer = [0u8; 4];
    client.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"ping");
    echo.join().unwrap();
    link.close();
}

/// Without Unix sockets a link has no socket to connect to.
#[cfg(not(unix))]
pub fn a_port_link_carries_bytes_to_the_host_port_and_back(_subject: &dyn Subject) {}

/// A link to a host socket carries what is written to it to that socket, connected when the
/// connection comes, so a socket made after the link opened is reached; a socket that is not there
/// closes the connection (ADR 0054).
#[cfg(unix)]
pub fn a_socket_link_carries_bytes_to_the_host_socket_and_back(subject: &dyn Subject) {
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    let dir = tempfile::Builder::new()
        .prefix("s")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().join("service.sock");
    let link = subject.egress().open_socket(&path).expect("it opens");
    let mut refused = UnixStream::connect(link.address()).unwrap();
    let mut nothing = [0u8; 1];
    assert_eq!(
        refused.read(&mut nothing).unwrap_or(0),
        0,
        "nothing listens yet"
    );
    let server = UnixListener::bind(&path).unwrap();
    let echo = std::thread::spawn(move || {
        let (mut connection, _) = server.accept().unwrap();
        let mut asked = [0u8; 4];
        connection.read_exact(&mut asked).unwrap();
        connection.write_all(&asked).unwrap();
    });
    let mut client = UnixStream::connect(link.address()).unwrap();
    client.write_all(b"pong").unwrap();
    let mut answer = [0u8; 4];
    client.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"pong");
    echo.join().unwrap();
    link.close();
}

/// Without Unix sockets a link has no socket to connect to.
#[cfg(not(unix))]
pub fn a_socket_link_carries_bytes_to_the_host_socket_and_back(_subject: &dyn Subject) {}

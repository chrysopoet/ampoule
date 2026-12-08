//! The guest's side of the relay: a loopback listener whose connections are carried to the host's
//! relay, byte for byte. A command in the guest reaches the network only through it (ADR 0003).

use std::io;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::thread;

/// How a connection to the host's relay is made: a connected stream socket, which the forwarder
/// reads, writes and shuts down.
pub type Connect = Arc<dyn Fn() -> io::Result<UnixStream> + Send + Sync>;

/// Accepts connections on `listener` for as long as it can, and carries each one to a new connection
/// made by `connect`. A connection that cannot be made is closed, so the client sees the end.
pub fn forward(listener: TcpListener, connect: Connect) {
    for client in listener.incoming().flatten() {
        let connect = connect.clone();
        thread::spawn(move || {
            let Ok(upstream) = connect() else {
                let _ = client.shutdown(Shutdown::Both);
                return;
            };
            carry(at_once(client), upstream);
        });
    }
}

/// `client`, set to send each write at once. The forwarder carries what a program writes, byte for
/// byte: with Nagle's algorithm on, a small write after another waits for the guest kernel's delayed
/// acknowledgement, which made each message of a program that talks in small lines wait about 40 ms.
fn at_once(client: TcpStream) -> TcpStream {
    let _ = client.set_nodelay(true);
    client
}

/// Copies both ways until both sides have finished. Each side that ends sends its end on, so the
/// other side ends too.
fn carry(client: TcpStream, upstream: UnixStream) {
    let (Ok(mut client_reader), Ok(mut upstream_reader)) =
        (client.try_clone(), upstream.try_clone())
    else {
        return;
    };
    let (mut client_writer, mut upstream_writer) = (client, upstream);
    let to_upstream = thread::spawn(move || {
        let _ = io::copy(&mut client_reader, &mut upstream_writer);
        let _ = upstream_writer.shutdown(Shutdown::Write);
    });
    let _ = io::copy(&mut upstream_reader, &mut client_writer);
    let _ = client_writer.shutdown(Shutdown::Write);
    let _ = to_upstream.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    /// A regression test: the carried connection sends each write at once.
    #[test]
    fn a_carried_connection_sends_each_write_at_once() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        assert!(
            !accepted.nodelay().unwrap(),
            "off until the forwarder sets it"
        );
        assert!(at_once(accepted).nodelay().unwrap());
        drop(client);
    }

    /// A host that reads four bytes, answers `pong`, and closes.
    #[test]
    fn a_connection_is_carried_both_ways_to_the_host_and_back() {
        let (host_side, guest_side) = UnixStream::pair().unwrap();
        let host = thread::spawn(move || {
            let mut host_side = host_side;
            let mut asked = [0u8; 4];
            host_side.read_exact(&mut asked).unwrap();
            assert_eq!(&asked, b"ping");
            host_side.write_all(b"pong").unwrap();
        });
        let slot = std::sync::Mutex::new(Some(guest_side));
        let connect: Connect = Arc::new(move || {
            slot.lock()
                .unwrap()
                .take()
                .ok_or_else(|| io::Error::other("used"))
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || forward(listener, connect));

        let mut client = TcpStream::connect(address).unwrap();
        client.write_all(b"ping").unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "pong");
        host.join().unwrap();
    }

    #[test]
    fn a_connection_the_host_refuses_is_closed_for_the_client() {
        let connect: Connect = Arc::new(|| Err(io::Error::other("no relay")));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || forward(listener, connect));
        let mut client = TcpStream::connect(address).unwrap();
        let mut answer = Vec::new();
        client.read_to_end(&mut answer).unwrap();
        assert!(answer.is_empty());
    }
}

//! The channel's behaviour (ADR 0068): order, ends, limits, refusals, cancels, and the listener.
//! Unix only: the tests pair Unix streams, and the listener is the host's, a Unix socket.

#![cfg(unix)]

mod support;

use std::os::unix::net::UnixStream;
use std::thread;

use ampoule_channel::{Channel, ChannelError, Listener, DEFAULT_LIMIT, MAX_LIMIT};
use support::{frame, Memory};

fn pair() -> (Channel<UnixStream>, Channel<UnixStream>) {
    let (a, b) = UnixStream::pair().unwrap();
    (Channel::new(a).unwrap(), Channel::new(b).unwrap())
}

fn code(result: Result<Option<Vec<u8>>, ChannelError>) -> &'static str {
    result.unwrap_err().code()
}

#[test]
fn messages_arrive_whole_and_in_order_both_ways() {
    let (host, mut guest) = pair();
    for message in [&b"first"[..], b"", b"third"] {
        host.send(message).unwrap();
    }
    assert_eq!(guest.receive().unwrap().unwrap(), b"first");
    assert_eq!(guest.receive().unwrap().unwrap(), b"");
    assert_eq!(guest.receive().unwrap().unwrap(), b"third");
    guest.send(b"back").unwrap();
    let mut host = host;
    assert_eq!(host.receive().unwrap().unwrap(), b"back");
}

#[test]
fn after_the_peers_end_every_receive_is_none_and_this_end_still_sends() {
    let (mut host, mut guest) = pair();
    host.send(b"last").unwrap();
    host.end().unwrap();
    assert_eq!(guest.receive().unwrap().unwrap(), b"last");
    assert_eq!(guest.receive().unwrap(), None);
    assert_eq!(guest.receive().unwrap(), None);
    assert_eq!(host.send(b"more").unwrap_err().code(), "channel_ended");
    assert_eq!(host.end().unwrap_err().code(), "channel_ended");
    guest.send(b"reply").unwrap();
    assert_eq!(host.receive().unwrap().unwrap(), b"reply");
}

#[test]
fn a_message_over_the_limit_is_refused_on_send_and_the_channel_goes_on() {
    let (a, b) = UnixStream::pair().unwrap();
    let small = Channel::with_limit(a, 4).unwrap();
    let mut peer = Channel::with_limit(b, 4).unwrap();
    let error = small.send(b"12345").unwrap_err();
    assert!(matches!(
        error,
        ChannelError::TooLarge {
            length: 5,
            limit: 4
        }
    ));
    small.send(b"1234").unwrap();
    assert_eq!(peer.receive().unwrap().unwrap(), b"1234");
}

#[test]
fn a_frame_over_the_receivers_limit_is_refused_and_the_channel_is_broken() {
    let mut bytes = frame(0, b"12345");
    bytes.extend(frame(0, b"ok"));
    let mut channel = Channel::with_limit(Memory::reading(bytes), 4).unwrap();
    let error = channel.receive().unwrap_err();
    assert!(matches!(
        error,
        ChannelError::TooLarge {
            length: 5,
            limit: 4
        }
    ));
    assert_eq!(code(channel.receive()), "channel_broken");
}

#[test]
fn a_length_far_over_the_limit_is_refused_before_its_bytes_are_read() {
    // A length of 4 GiB with no bytes after it: refused from the length alone.
    let mut channel = Channel::new(Memory::reading(vec![0xff, 0xff, 0xff, 0xff])).unwrap();
    assert_eq!(code(channel.receive()), "channel_too_large");
}

#[test]
fn a_frame_of_no_known_kind_is_malformed() {
    for bytes in [
        frame(3, b""),
        frame(1, b"x"),
        frame(2, b"x"),
        vec![0, 0, 0, 0],
    ] {
        let mut channel = Channel::new(Memory::reading(bytes.clone())).unwrap();
        assert_eq!(code(channel.receive()), "channel_malformed", "{bytes:?}");
    }
}

#[test]
fn a_connection_that_ends_without_the_peers_end_is_cut() {
    let mut between = Channel::new(Memory::reading(frame(0, b"one"))).unwrap();
    assert_eq!(between.receive().unwrap().unwrap(), b"one");
    assert_eq!(code(between.receive()), "channel_cut");
    let mut inside = frame(0, b"half");
    inside.truncate(6);
    let mut inside = Channel::new(Memory::reading(inside)).unwrap();
    assert_eq!(code(inside.receive()), "channel_cut");
}

#[test]
fn each_message_is_one_write_of_its_whole_frame() {
    // The regression of a small write held back by Nagle's algorithm: a frame's length and its
    // bytes are never two writes, so a connection has no small write waiting for an acknowledgement.
    let memory = Memory::default();
    let channel = Channel::new(memory.clone()).unwrap();
    channel.send(b"a").unwrap();
    channel.send(b"bc").unwrap();
    channel.end().unwrap();
    let writes = memory.writes.lock().unwrap().clone();
    assert_eq!(writes, vec![frame(0, b"a"), frame(0, b"bc"), frame(1, b"")]);
}

#[test]
fn a_cancel_wakes_a_waiting_receive_and_the_peer_is_told() {
    let (mut host, mut guest) = pair();
    let canceller = host.canceller();
    let waiting = thread::spawn(move || {
        let result = host.receive();
        (result.map_err(|e| e.code()), host)
    });
    canceller.cancel();
    let (result, host) = waiting.join().unwrap();
    assert_eq!(result, Err("channel_cancelled"));
    assert_eq!(host.send(b"x").unwrap_err().code(), "channel_cancelled");
    assert_eq!(code(guest.receive()), "channel_peer_cancelled");
    canceller.cancel();
}

#[test]
fn a_cancel_stops_a_send_that_waits_for_a_peer_that_does_not_read() {
    let (host, mut guest) = pair();
    let canceller = host.canceller();
    let sending = thread::spawn(move || {
        let message = vec![7u8; DEFAULT_LIMIT];
        // The peer never reads, so a send soon waits; only the cancel ends this loop.
        loop {
            if let Err(error) = host.send(&message) {
                return error.code();
            }
        }
    });
    canceller.cancel();
    assert_eq!(sending.join().unwrap(), "channel_cancelled");
    loop {
        match guest.receive() {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the peer did not end"),
            Err(error) => {
                assert!(
                    ["channel_cut", "channel_peer_cancelled"].contains(&error.code()),
                    "{error}"
                );
                break;
            }
        }
    }
}

#[test]
fn senders_on_many_threads_never_interleave_and_each_keeps_its_order() {
    let (host, guest) = pair();
    let (sender, _) = host.split();
    let (_, mut receiver) = guest.split();
    let threads: Vec<_> = (0..8u8)
        .map(|id| {
            let sender = sender.clone();
            thread::spawn(move || {
                for n in 0..100u32 {
                    let mut message = vec![id; 300];
                    message.extend_from_slice(&n.to_be_bytes());
                    sender.send(&message).unwrap();
                }
            })
        })
        .collect();
    let mut next = [0u32; 8];
    for _ in 0..800 {
        let message = receiver.receive().unwrap().unwrap();
        assert_eq!(message.len(), 304);
        let id = message[0];
        assert!(message[..300].iter().all(|byte| *byte == id), "interleaved");
        let n = u32::from_be_bytes(message[300..].try_into().unwrap());
        assert_eq!(n, next[id as usize], "out of order");
        next[id as usize] += 1;
    }
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn a_limit_of_zero_or_over_the_maximum_is_refused() {
    for limit in [0, MAX_LIMIT + 1] {
        let error = Channel::with_limit(Memory::default(), limit).err().unwrap();
        assert_eq!(error.code(), "channel_limit_invalid");
    }
    assert!(Channel::with_limit(Memory::default(), MAX_LIMIT).is_ok());
}

#[test]
fn every_error_has_a_listed_code() {
    let errors = [
        ChannelError::Io(std::io::ErrorKind::Other.into()),
        ChannelError::TooLarge {
            length: 2,
            limit: 1,
        },
        ChannelError::LimitInvalid { limit: 0 },
        ChannelError::Malformed,
        ChannelError::Cut,
        ChannelError::Cancelled,
        ChannelError::PeerCancelled,
        ChannelError::Ended,
        ChannelError::Broken,
    ];
    assert_eq!(errors.len(), ChannelError::CODES.len());
    for error in errors {
        assert!(ChannelError::CODES.contains(&error.code()), "{error}");
    }
}

#[test]
fn a_listener_gives_a_channel_to_each_connection_on_a_socket_only_its_owner_may_open() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("channel.sock");
    let listener = Listener::bind(&path).unwrap();
    assert_eq!(listener.path(), path);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let guest = thread::spawn({
        let path = path.clone();
        move || {
            let mut channel = Channel::new(UnixStream::connect(path).unwrap()).unwrap();
            channel.send(b"hello").unwrap();
            channel.receive().unwrap().unwrap()
        }
    });
    let mut host = listener.accept().unwrap();
    assert_eq!(host.receive().unwrap().unwrap(), b"hello");
    host.send(b"welcome").unwrap();
    assert_eq!(guest.join().unwrap(), b"welcome");
    assert_eq!(
        Listener::bind(&path).err().unwrap().code(),
        "channel_io",
        "a file already at the path is not replaced"
    );
    drop(listener);
    assert!(!path.exists(), "the socket is removed with its listener");
}

#[test]
fn a_cancel_stops_a_waiting_accept() {
    let folder = tempfile::tempdir().unwrap();
    let listener = Listener::bind(folder.path().join("channel.sock")).unwrap();
    let canceller = listener.canceller();
    let waiting = thread::spawn(move || listener.accept().err().map(|error| error.code()));
    canceller.cancel();
    assert_eq!(waiting.join().unwrap(), Some("channel_cancelled"));
}

#[test]
fn a_channel_over_tcp_sends_each_write_at_once() {
    // The other half of the Nagle regression: a TCP connection, such as a guest's to its granted
    // port, has Nagle's algorithm off once it carries a channel.
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let accepted = thread::spawn(move || server.accept().unwrap().0);
    let mut channel = Channel::connect(address).unwrap();
    let stream = accepted.join().unwrap();
    assert!(!stream.nodelay().unwrap(), "a new connection has Nagle on");
    let host = Channel::over_tcp(stream.try_clone().unwrap()).unwrap();
    assert!(stream.nodelay().unwrap(), "a channel turns it off");
    host.send(b"ping").unwrap();
    assert_eq!(channel.receive().unwrap().unwrap(), b"ping");
}

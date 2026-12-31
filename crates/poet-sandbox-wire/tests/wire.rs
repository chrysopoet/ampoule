//! The wire format: every message survives a round trip, and the decoders refuse bad input
//! without panicking (a property and a mutation test, with a generator that is the same on every run).

use poet_sandbox_wire::*;

struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % limit
    }
    fn bytes(&mut self) -> Vec<u8> {
        let len = self.below(20);
        (0..len).map(|_| self.below(256) as u8).collect()
    }
    fn text(&mut self) -> String {
        (0..self.below(12))
            .map(|_| (b'a' + self.below(26) as u8) as char)
            .collect()
    }
}

fn request(n: &mut Numbers) -> Request {
    match n.below(3) {
        0 => Request::Ping,
        1 => Request::Check,
        _ => Request::Run(RunRequest {
            argv: (0..n.below(5)).map(|_| n.bytes()).collect(),
            dir: (n.below(2) == 0).then(|| n.bytes()),
            env: (0..n.below(4)).map(|_| (n.bytes(), n.bytes())).collect(),
        }),
    }
}

fn response(n: &mut Numbers) -> Response {
    match n.below(5) {
        0 => Response::Pong,
        1 => Response::Checked(Checks {
            build: n.text(),
            interfaces: (0..n.below(3)).map(|_| n.text()).collect(),
            mounts: (0..n.below(3))
                .map(|_| Mount {
                    path: n.text(),
                    read_only: n.below(2) == 0,
                })
                .collect(),
        }),
        2 => Response::Output {
            stream: if n.below(2) == 0 {
                Stream::Stdout
            } else {
                Stream::Stderr
            },
            data: n.bytes(),
        },
        3 => Response::Exited(if n.below(2) == 0 {
            Exit::Code(n.below(512) as i32 - 256)
        } else {
            Exit::Signal(n.below(65) as i32)
        }),
        _ => Response::Refused(
            [
                Refusal::NoProgram,
                Refusal::NotFound,
                Refusal::NotAllowed,
                Refusal::Other,
            ][n.below(4) as usize],
        ),
    }
}

fn encoded_request(r: &Request) -> Vec<u8> {
    let mut out = Vec::new();
    write_request(&mut out, r).unwrap();
    out
}

fn encoded_response(r: &Response) -> Vec<u8> {
    let mut out = Vec::new();
    write_response(&mut out, r).unwrap();
    out
}

#[test]
fn every_generated_message_survives_a_round_trip() {
    let mut n = Numbers(1);
    for _ in 0..2000 {
        let sent = request(&mut n);
        assert_eq!(
            read_request(&mut &encoded_request(&sent)[..]).unwrap(),
            Some(sent)
        );
        let sent = response(&mut n);
        assert_eq!(
            read_response(&mut &encoded_response(&sent)[..]).unwrap(),
            Some(sent)
        );
    }
}

#[test]
fn several_frames_are_read_in_turn_and_a_clean_end_is_none() {
    let mut stream = encoded_response(&Response::Pong);
    stream.extend(encoded_response(&Response::Exited(Exit::Code(3))));
    let mut from = &stream[..];
    assert_eq!(read_response(&mut from).unwrap(), Some(Response::Pong));
    assert_eq!(
        read_response(&mut from).unwrap(),
        Some(Response::Exited(Exit::Code(3)))
    );
    assert_eq!(read_response(&mut from).unwrap(), None);
}

#[test]
fn a_frame_longer_than_the_limit_is_refused_before_it_is_read() {
    let frame = ((MAX_FRAME + 1) as u32).to_be_bytes();
    assert!(matches!(
        read_request(&mut &frame[..]),
        Err(WireError::TooLarge { .. })
    ));
    let big = Response::Output {
        stream: Stream::Stdout,
        data: vec![0; MAX_FRAME],
    };
    assert!(matches!(
        write_response(&mut Vec::new(), &big),
        Err(WireError::TooLarge { .. })
    ));
}

#[test]
fn a_connection_cut_inside_a_frame_is_an_error_not_a_clean_end() {
    let whole = encoded_request(&Request::Ping);
    for cut in 1..whole.len() {
        assert!(
            matches!(read_request(&mut &whole[..cut]), Err(WireError::Io(_))),
            "cut at {cut}"
        );
    }
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(payload);
    out
}

#[test]
fn bad_payloads_are_refused_with_their_own_error() {
    let refused = |payload: &[u8]| read_response(&mut &frame(payload)[..]).unwrap_err();
    assert!(matches!(refused(&[]), WireError::Truncated));
    assert!(matches!(refused(&[99]), WireError::UnknownTag(99)));
    assert!(matches!(refused(&[1, 0]), WireError::TrailingBytes));
    assert!(matches!(refused(&[3, 7, 0, 0, 0, 0]), WireError::Malformed));
    assert!(matches!(refused(&[4, 0, 0, 0]), WireError::Truncated));
    assert!(matches!(
        refused(&[2, 0, 0, 0, 2, 0xff, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0]),
        WireError::Malformed
    ));
    // A list that claims more items than there are bytes allocates nothing.
    assert!(matches!(
        refused(&[2, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]),
        WireError::Malformed
    ));
    let mount = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2];
    assert!(matches!(refused(&mount), WireError::Malformed));
    let request = |payload: &[u8]| read_request(&mut &frame(payload)[..]).unwrap_err();
    assert!(matches!(request(&[3, 0, 0, 0, 1]), WireError::Malformed));
    assert!(matches!(request(&[3, 0, 0, 0, 0]), WireError::Truncated));
}

/// Random bytes, and valid frames with bytes changed, cut or added, never panic the decoders.
#[test]
fn mutated_and_random_input_never_panics() {
    let mut n = Numbers(99);
    for _ in 0..20000 {
        let mut bytes = if n.below(3) == 0 {
            (0..n.below(64)).map(|_| n.below(256) as u8).collect()
        } else if n.below(2) == 0 {
            encoded_request(&request(&mut n))
        } else {
            encoded_response(&response(&mut n))
        };
        for _ in 0..n.below(4) {
            match n.below(3) {
                0 if !bytes.is_empty() => {
                    let at = n.below(bytes.len() as u64) as usize;
                    bytes[at] = n.below(256) as u8;
                }
                1 => bytes.truncate(n.below(bytes.len() as u64 + 1) as usize),
                _ => bytes.push(n.below(256) as u8),
            }
        }
        let _ = read_request(&mut &bytes[..]);
        let _ = read_response(&mut &bytes[..]);
    }
}

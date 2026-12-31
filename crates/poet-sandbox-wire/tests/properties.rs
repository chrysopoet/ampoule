//! Property and fuzz tests of the encoding (ADR p34v). The seed and the number of cases are fixed,
//! so every run checks the same inputs.

use std::io::Cursor;

use poet_sandbox_wire::{
    read_request, read_response, write_request, write_response, Checks, Exit, Mount, Refusal,
    Request, Response, RunRequest, Stream, WireError, MAX_FRAME,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn config() -> Config {
    Config {
        cases: 512,
        rng_seed: RngSeed::Fixed(0x0061_6d70_6f75_6c65),
        failure_persistence: None,
        ..Config::default()
    }
}

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..24)
}

fn text() -> impl Strategy<Value = String> {
    ".{0,16}"
}

fn request() -> impl Strategy<Value = Request> {
    prop_oneof![
        Just(Request::Ping),
        Just(Request::Check),
        (
            prop::collection::vec(bytes(), 0..5),
            prop::option::of(bytes()),
            prop::collection::vec((bytes(), bytes()), 0..4),
        )
            .prop_map(|(argv, dir, env)| Request::Run(RunRequest { argv, dir, env })),
        (
            prop::collection::vec(bytes(), 0..5),
            prop::option::of(bytes()),
            any::<u16>(),
            any::<u16>(),
        )
            .prop_map(|(argv, dir, rows, cols)| Request::Terminal {
                run: RunRequest {
                    argv,
                    dir,
                    env: vec![]
                },
                rows,
                cols,
            }),
        bytes().prop_map(Request::Input),
        (any::<u16>(), any::<u16>()).prop_map(|(rows, cols)| Request::Resize { rows, cols }),
    ]
}

fn response() -> impl Strategy<Value = Response> {
    let stream = prop_oneof![Just(Stream::Stdout), Just(Stream::Stderr)];
    let exit = prop_oneof![
        any::<i32>().prop_map(Exit::Code),
        any::<i32>().prop_map(Exit::Signal)
    ];
    let refusal = prop_oneof![
        Just(Refusal::NoProgram),
        Just(Refusal::NotFound),
        Just(Refusal::NotAllowed),
        Just(Refusal::Other),
    ];
    let mount = (text(), any::<bool>()).prop_map(|(path, read_only)| Mount { path, read_only });
    let checks = (
        text(),
        prop::collection::vec(text(), 0..4),
        prop::collection::vec(mount, 0..4),
    )
        .prop_map(|(build, interfaces, mounts)| Checks {
            build,
            interfaces,
            mounts,
        });
    prop_oneof![
        Just(Response::Pong),
        checks.prop_map(Response::Checked),
        (stream, bytes()).prop_map(|(stream, data)| Response::Output { stream, data }),
        exit.prop_map(Response::Exited),
        refusal.prop_map(Response::Refused),
    ]
}

fn encoded_request(request: &Request) -> Vec<u8> {
    let mut frame = Vec::new();
    write_request(&mut frame, request).unwrap();
    frame
}

fn encoded_response(response: &Response) -> Vec<u8> {
    let mut frame = Vec::new();
    write_response(&mut frame, response).unwrap();
    frame
}

/// A frame around `payload`, whatever it holds.
fn frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(payload);
    frame
}

/// A change to a valid frame's payload: a byte replaced, the end cut off, or bytes added.
#[derive(Debug, Clone)]
enum Mutation {
    Replace(usize, u8),
    Cut(usize),
    Append(Vec<u8>),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<usize>(), any::<u8>()).prop_map(|(at, byte)| Mutation::Replace(at, byte)),
        any::<usize>().prop_map(Mutation::Cut),
        bytes().prop_map(Mutation::Append),
    ]
}

/// The payload of a valid frame, changed by `mutations`, in a frame of its new length.
fn mutated(valid: &[u8], mutations: &[Mutation]) -> Vec<u8> {
    let mut payload = valid[4..].to_vec();
    for mutation in mutations {
        match mutation {
            Mutation::Replace(at, byte) if !payload.is_empty() => {
                let at = at % payload.len();
                payload[at] = *byte;
            }
            Mutation::Replace(..) => {}
            Mutation::Cut(at) => payload.truncate(at % (payload.len() + 1)),
            Mutation::Append(more) => payload.extend_from_slice(more),
        }
    }
    frame(&payload)
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn every_request_decodes_to_itself(request in request()) {
        let decoded = read_request(&mut Cursor::new(encoded_request(&request))).unwrap();
        prop_assert_eq!(decoded, Some(request));
    }

    #[test]
    fn every_response_decodes_to_itself(response in response()) {
        let decoded = read_response(&mut Cursor::new(encoded_response(&response))).unwrap();
        prop_assert_eq!(decoded, Some(response));
    }

    /// A payload that decodes to a message is the payload that message encodes to, so no two byte
    /// strings mean one message; and random payloads never make the decoder panic.
    #[test]
    fn a_random_payload_is_a_message_in_its_one_encoding_or_an_error(
        payload in prop::collection::vec(any::<u8>(), 0..64)
    ) {
        let framed = frame(&payload);
        if let Ok(Some(request)) = read_request(&mut Cursor::new(&framed)) {
            prop_assert_eq!(encoded_request(&request), framed.clone());
        }
        if let Ok(Some(response)) = read_response(&mut Cursor::new(&framed)) {
            prop_assert_eq!(encoded_response(&response), framed);
        }
    }

    #[test]
    fn a_changed_request_is_a_message_in_its_one_encoding_or_an_error(
        request in request(),
        mutations in prop::collection::vec(mutation(), 1..4),
    ) {
        let framed = mutated(&encoded_request(&request), &mutations);
        if let Ok(Some(decoded)) = read_request(&mut Cursor::new(&framed)) {
            prop_assert_eq!(encoded_request(&decoded), framed);
        }
    }

    #[test]
    fn a_changed_response_is_a_message_in_its_one_encoding_or_an_error(
        response in response(),
        mutations in prop::collection::vec(mutation(), 1..4),
    ) {
        let framed = mutated(&encoded_response(&response), &mutations);
        if let Ok(Some(decoded)) = read_response(&mut Cursor::new(&framed)) {
            prop_assert_eq!(encoded_response(&decoded), framed);
        }
    }

    /// Random bytes, read as a stream of frames, end in a clean end, a message or an error, and never
    /// a panic.
    #[test]
    fn random_bytes_as_frames_never_make_the_decoder_panic(
        stream in prop::collection::vec(any::<u8>(), 0..96)
    ) {
        let mut requests = Cursor::new(&stream);
        while let Ok(Some(_)) = read_request(&mut requests) {}
        let mut responses = Cursor::new(&stream);
        while let Ok(Some(_)) = read_response(&mut responses) {}
    }

    #[test]
    fn a_frame_longer_than_the_limit_is_refused_whatever_follows(
        excess in 1u32..1_000_000,
        rest in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let length = MAX_FRAME as u32 + excess;
        let mut framed = length.to_be_bytes().to_vec();
        framed.extend_from_slice(&rest);
        let refused = matches!(
            read_response(&mut Cursor::new(&framed)),
            Err(WireError::TooLarge { length: got }) if got == length as usize
        );
        prop_assert!(refused);
        let refused = matches!(
            read_request(&mut Cursor::new(&framed)),
            Err(WireError::TooLarge { .. })
        );
        prop_assert!(refused);
    }
}

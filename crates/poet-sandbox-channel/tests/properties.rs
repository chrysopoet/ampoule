//! Property and fuzz tests of the channel's frame reader (ADR 34ff, in the form of ADR p34v): the
//! peer is not trusted, so no input makes a receive panic or loop. The seed and the number of cases
//! are fixed, so every run checks the same inputs.

mod support;

use poet_sandbox_channel::{Channel, ChannelError};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use support::Memory;

const LIMIT: usize = 64;

fn config() -> Config {
    Config {
        cases: 512,
        rng_seed: RngSeed::Fixed(0x0063_6861_6e6e_656c),
        failure_persistence: None,
        ..Config::default()
    }
}

fn messages() -> impl Strategy<Value = Vec<Vec<u8>>> {
    prop::collection::vec(prop::collection::vec(any::<u8>(), 0..=LIMIT), 0..8)
}

/// The bytes a channel writes for `messages` and its end.
fn encoded(messages: &[Vec<u8>]) -> Vec<u8> {
    let memory = Memory::default();
    let channel = Channel::with_limit(memory.clone(), LIMIT).unwrap();
    for message in messages {
        channel.send(message).unwrap();
    }
    channel.end().unwrap();
    memory.written()
}

/// Receives from `bytes` until the end or an error. Each receive reads at least one byte, or
/// ends the loop, so it is bounded by the input's length.
fn drain(bytes: Vec<u8>) -> (Vec<Vec<u8>>, Result<(), ChannelError>) {
    let limit = bytes.len() + 1;
    let mut channel = Channel::with_limit(Memory::reading(bytes), LIMIT).unwrap();
    let mut got = Vec::new();
    for _ in 0..limit {
        match channel.receive() {
            Ok(Some(message)) => got.push(message),
            Ok(None) => return (got, Ok(())),
            Err(error) => {
                assert!(ChannelError::CODES.contains(&error.code()));
                return (got, Err(error));
            }
        }
    }
    panic!("a receive read no byte and gave no end")
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn every_sequence_of_messages_is_received_as_it_was_sent(messages in messages()) {
        let (got, end) = drain(encoded(&messages));
        prop_assert!(end.is_ok());
        prop_assert_eq!(got, messages);
    }

    #[test]
    fn random_bytes_never_make_a_receive_panic(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        let _ = drain(bytes);
    }

    #[test]
    fn altered_frames_never_make_a_receive_panic(
        messages in messages(),
        at in any::<prop::sample::Index>(),
        byte in any::<u8>(),
        how in 0..3u8,
        tail in prop::collection::vec(any::<u8>(), 0..16),
    ) {
        let mut bytes = encoded(&messages);
        let i = at.index(bytes.len());
        match how {
            0 => bytes[i] = byte,
            1 => bytes.truncate(i),
            _ => bytes.extend_from_slice(&tail),
        }
        let _ = drain(bytes);
    }

    #[test]
    fn a_length_over_the_limit_is_refused_whatever_follows(
        over in (LIMIT as u32 + 2)..=u32::MAX,
        rest in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let mut bytes = over.to_be_bytes().to_vec();
        bytes.extend(rest);
        let (got, end) = drain(bytes);
        prop_assert!(got.is_empty());
        let is_too_large = matches!(end, Err(ChannelError::TooLarge { .. }));
        prop_assert!(is_too_large);
    }
}

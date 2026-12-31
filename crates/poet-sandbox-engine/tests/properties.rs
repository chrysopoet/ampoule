//! The runner's answers are read by the host from another process, so the decoder is strict and
//! never panics.

use poet_proc::NotStarted;
use poet_sandbox::Stream;
use poet_sandbox_engine::protocol::{Answer, End};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

fn end() -> impl Strategy<Value = End> {
    prop_oneof![
        any::<i32>().prop_map(End::Code),
        prop_oneof![
            Just(NotStarted::NotFound),
            Just(NotStarted::NotAllowed),
            Just(NotStarted::Other)
        ]
        .prop_map(End::NotStarted),
        any::<u64>().prop_map(End::UnknownCall),
        ".{0,40}".prop_map(End::Failed),
        Just(End::KeepRefused),
    ]
}

fn answer() -> impl Strategy<Value = Answer> {
    let bytes = || proptest::collection::vec(any::<u8>(), 0..64);
    prop_oneof![
        Just(Answer::Pong),
        (
            ".{0,20}",
            proptest::collection::vec((".{0,20}", any::<bool>()), 0..4)
        )
            .prop_map(|(build, mounts)| Answer::Checked { build, mounts }),
        (end(), bytes(), bytes(), any::<bool>()).prop_map(|(end, stdout, stderr, truncated)| {
            Answer::Ran {
                end,
                stdout,
                stderr,
                truncated,
            }
        }),
        (any::<bool>(), bytes()).prop_map(|(err, data)| Answer::Output {
            stream: if err { Stream::Stderr } else { Stream::Stdout },
            data,
        }),
        any::<u64>().prop_map(|memory| Answer::Peak { memory }),
        (any::<u32>(), any::<[u8; 32]>(), any::<u64>(), bytes()).prop_map(
            |(number, digest, memory, output)| Answer::Kept {
                number,
                digest,
                checked: [memory; 7],
                memory,
                output,
            }
        ),
    ]
}

/// A runner with a fixed seed, so a run of the tests is the same every time.
fn runner() -> TestRunner {
    TestRunner::new_with_rng(
        Config {
            cases: 512,
            failure_persistence: None,
            ..Config::default()
        },
        TestRng::from_seed(RngAlgorithm::ChaCha, &[7; 32]),
    )
}

#[test]
fn every_answer_decodes_to_itself_and_random_bytes_never_panic() {
    runner()
        .run(&answer(), |answer| {
            let bytes = answer.encode();
            prop_assert_eq!(Answer::decode(&bytes), Ok(answer));
            // Cut short or with bytes left over, it is refused.
            prop_assert!(Answer::decode(&bytes[..bytes.len() - 1]).is_err());
            let mut longer = bytes.clone();
            longer.push(0);
            prop_assert!(Answer::decode(&longer).is_err());
            Ok(())
        })
        .unwrap();
    runner()
        .run(&proptest::collection::vec(any::<u8>(), 0..256), |bytes| {
            let _ = Answer::decode(&bytes);
            Ok(())
        })
        .unwrap();
}

//! What the tier cannot give a world is refused at `boot`, with `tier_unsupported` and the feature,
//! before a runner starts.

use std::path::PathBuf;
use std::time::Duration;

use ampoule_belljar::BelljarMachine;
use ampoule_sandbox::{Disk, Error, ErrorCode, Machine, Overlay, TierFeature, World};
use sequester::{Execution, Program, Service, Start};

/// A program that fails the test if anything is started with it.
struct NothingStarts;

impl Program for NothingStarts {
    fn execute(
        &self,
        start: &Start,
        _limit: Option<Duration>,
    ) -> Result<Execution, sequester::Error> {
        panic!("{start:?} was run")
    }
    fn start(&self, start: &Start) -> Result<Box<dyn Service>, sequester::Error> {
        panic!("{start:?} was started")
    }
}

fn world() -> World {
    World {
        image: PathBuf::from("/nonexistent/root"),
        image_digest: "0".repeat(64),
        grants: vec![],
        memory_mib: 512,
        cpus: 2,
        relay: None,
        trust: None,
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        overlay: None,
        disks: vec![],
    }
}

#[test]
fn each_feature_the_tier_cannot_give_is_refused_before_a_runner_starts() {
    let cases: Vec<(World, TierFeature)> = vec![
        (
            World {
                relay: Some("/tmp/relay.sock".into()),
                ..world()
            },
            TierFeature::Network,
        ),
        (
            World {
                ports: vec![(8080, "/tmp/port.sock".into())],
                ..world()
            },
            TierFeature::HostPorts,
        ),
        (
            World {
                disks: vec![Disk {
                    image: "/tmp/pack.erofs".into(),
                    guest: "/opt/pack".into(),
                }],
                ..world()
            },
            TierFeature::Disks,
        ),
        (
            World {
                overlay: Some(Overlay {
                    target: "/opt".into(),
                    lower: "/opt/lower".into(),
                    upper: "/opt/upper".into(),
                    work: "/opt/work".into(),
                }),
                ..world()
            },
            TierFeature::Overlay,
        ),
        (
            World {
                trust: Some("-----BEGIN CERTIFICATE-----".into()),
                ..world()
            },
            TierFeature::Trust,
        ),
    ];
    let machine = BelljarMachine::new(Box::new(NothingStarts), "/nonexistent/runner");
    for (world, feature) in cases {
        match machine.boot(&world) {
            Err(error) => {
                assert_eq!(error.code(), ErrorCode::TierUnsupported, "{error}");
                match error {
                    Error::TierUnsupported { tier, feature: got } => {
                        assert_eq!(tier, ampoule_belljar::TIER);
                        assert_eq!(got, feature);
                    }
                    other => panic!("{other}"),
                }
            }
            Ok(_) => panic!("a world asking for {feature:?} booted"),
        }
    }
}

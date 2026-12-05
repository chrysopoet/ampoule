//! A fake engine sandbox, and the contract every [`Confiner`] passes (ADR 0017).

use std::io;
use std::path::{Path, PathBuf};

use ampoule::{Program, Service, ServiceState, Start};
use ampoule_sandbox::{Confiner, EngineFile, EngineRequest, Error, ErrorCode};

/// A [`Confiner`] that checks the request as the core says, and runs nothing: its engine is a fake
/// service that runs until it is stopped. It can fail to start on demand.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeConfiner {
    /// Every start fails with [`Error::SandboxUnavailable`].
    pub cannot_start: bool,
}

impl Confiner for FakeConfiner {
    fn start(&self, request: &EngineRequest) -> Result<Box<dyn Service>, Error> {
        request.validate()?;
        if self.cannot_start {
            return Err(Error::SandboxUnavailable {
                missing: "a fake helper".to_string(),
                source: io::Error::other("the fake cannot start engines"),
            });
        }
        crate::Fake::default()
            .start(&Start::new("sleep"))
            .map_err(|error| Error::SandboxUnavailable {
                missing: "a fake engine".to_string(),
                source: io::Error::other(error.to_string()),
            })
    }
}

/// How to make, for one adapter, the confiner and an engine the cases need.
pub trait Subject {
    /// The confiner under test.
    fn confiner(&self) -> Box<dyn Confiner>;
    /// An engine in `dir` whose program runs until it is stopped.
    fn engine(&self, dir: &Path) -> EngineRequest;
}

/// A request in `dir` with an engine folder holding `program`, an executable script that runs
/// until it is stopped, and one file, for subjects that run real programs.
pub fn sleeping_engine(dir: &Path) -> EngineRequest {
    let engine = dir.join("engine");
    std::fs::create_dir_all(&engine).expect("engine folder");
    let program = engine.join("serve");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").expect("program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    std::fs::write(dir.join("model"), "words").expect("file");
    EngineRequest {
        engine,
        program: PathBuf::from("serve"),
        args: vec!["{files}/model".into()],
        files: vec![EngineFile {
            name: "model".into(),
            host: dir.join("model"),
        }],
        read_only: vec![],
        serves: false,
    }
}

/// Writes one `#[test]` for each case of the contract, in a module `engine_contract`, for the subject
/// that the first expression makes. A second argument, an attribute such as `#[ignore = "..."]`, is
/// put on every test, for adapters that need a real machine.
#[macro_export]
macro_rules! engine_contract {
    ($subject:expr $(, #[$attribute:meta])?) => {
        mod engine_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::engine::Subject {
                $subject
            }

            #[test]
            $(#[$attribute])?
            fn an_engine_runs_until_it_is_stopped() {
                $crate::engine::an_engine_runs_until_it_is_stopped(&subject());
            }
            #[test]
            $(#[$attribute])?
            fn a_dropped_engine_frees_its_place_for_the_next() {
                $crate::engine::a_dropped_engine_frees_its_place_for_the_next(&subject());
            }
            #[test]
            fn a_request_that_breaks_a_rule_is_refused() {
                $crate::engine::a_request_that_breaks_a_rule_is_refused(&subject());
            }
        }
    };
}

/// An engine runs until it is stopped, and then has ended.
pub fn an_engine_runs_until_it_is_stopped(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let mut service = subject
        .confiner()
        .start(&subject.engine(dir.path()))
        .expect("it starts");
    assert_eq!(service.state().unwrap(), ServiceState::Running);
    service.stop().expect("it stops");
    assert!(matches!(service.state().unwrap(), ServiceState::Exited(_)));
}

/// Engines dropped one after another never run out of places: each drop frees its own.
pub fn a_dropped_engine_frees_its_place_for_the_next(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let request = subject.engine(dir.path());
    let confiner = subject.confiner();
    for _ in 0..6 {
        let service = confiner.start(&request).expect("it starts");
        drop(service);
    }
}

/// A program outside the engine's folder is refused with `policy_invalid`, and nothing starts.
pub fn a_request_that_breaks_a_rule_is_refused(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let mut request = subject.engine(dir.path());
    request.program = PathBuf::from("../outside");
    match subject.confiner().start(&request) {
        Err(error) => assert_eq!(error.code(), ErrorCode::PolicyInvalid),
        Ok(_) => panic!("a request that breaks a rule started"),
    }
}

#[cfg(test)]
mod tests {
    struct Fake;

    impl super::Subject for Fake {
        fn confiner(&self) -> Box<dyn ampoule_sandbox::Confiner> {
            Box::new(super::FakeConfiner::default())
        }
        fn engine(&self, dir: &std::path::Path) -> ampoule_sandbox::EngineRequest {
            super::sleeping_engine(dir)
        }
    }

    crate::engine_contract!(Fake);

    #[test]
    fn a_confiner_that_cannot_start_says_so() {
        use ampoule_sandbox::Confiner;
        let dir = tempfile::tempdir().unwrap();
        let failing = super::FakeConfiner { cannot_start: true };
        match failing.start(&super::sleeping_engine(dir.path())) {
            Err(error) => assert_eq!(error.code(), ampoule_sandbox::ErrorCode::SandboxUnavailable),
            Ok(_) => panic!("started"),
        }
    }
}

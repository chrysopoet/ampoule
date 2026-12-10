//! A fake native sandbox, and the contract every [`Confiner`] passes (ADR 0014, ADR 0018,
//! ADR 0040).

use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Confiner, Error, ErrorCode, NativeFile, NativeRequest, NativeRun};
use sequester::{Program, ServiceState, Start};

/// The folder of the paths [`FakeConfiner`] gives for a socket. Nothing is made there.
pub const FAKE_SOCKETS: &str = "/fake/sockets";

/// What a serving program, as [`Subject::serving`] makes it, writes to each connection.
pub const SERVED: &[u8] = b"served\n";

/// A [`Confiner`] that checks the request as the core says, and runs nothing: its program is a fake
/// service that runs until it is stopped. It can fail to start on demand.
#[derive(Debug, Clone, Copy, Default)]
pub struct FakeConfiner {
    /// Every start fails with [`Error::SandboxUnavailable`].
    pub cannot_start: bool,
    /// What [`Confiner::can_withhold_gpu`] answers.
    pub withholds_gpu: bool,
    /// What [`Confiner::can_withhold_socket`] answers.
    pub withholds_socket: bool,
}

impl Confiner for FakeConfiner {
    /// A request with a socket gets the path `<FAKE_SOCKETS>/<name>`, where nothing listens.
    fn start(&self, request: &NativeRequest) -> Result<NativeRun, Error> {
        request.validate()?;
        if self.cannot_start {
            return Err(Error::SandboxUnavailable {
                missing: "a fake helper".to_string(),
                source: io::Error::other("the fake cannot start programs"),
            });
        }
        let service = sequester_testkit::Fake::default()
            .start(&Start::new("sleep"))
            .map_err(|error| Error::SandboxUnavailable {
                missing: "a fake program".to_string(),
                source: io::Error::other(error.to_string()),
            })?;
        Ok(NativeRun {
            service,
            socket: request
                .socket
                .as_ref()
                .map(|name| Path::new(FAKE_SOCKETS).join(name)),
        })
    }

    fn can_withhold_gpu(&self) -> bool {
        self.withholds_gpu
    }

    fn can_withhold_socket(&self) -> bool {
        self.withholds_socket
    }
}

/// How to make, for one adapter, the confiner and a request the cases need.
pub trait Subject {
    /// The confiner under test.
    fn confiner(&self) -> Box<dyn Confiner>;
    /// A request in `dir` whose program runs until it is stopped.
    fn request(&self, dir: &Path) -> NativeRequest;
    /// A request in `dir` with a socket, whose program binds it at `{socket}`, writes [`SERVED`]
    /// to each connection, and writes something on its standard error as it starts, for adapters
    /// that run real programs. `None` for a fake, whose program serves nothing.
    fn serving(&self, dir: &Path) -> Option<NativeRequest>;
}

/// A request in `dir` with a folder holding `program`, an executable script that runs until it is
/// stopped, and one file, for subjects that run real programs.
pub fn sleeping_program(dir: &Path) -> NativeRequest {
    let folder = dir.join("folder");
    std::fs::create_dir_all(&folder).expect("program folder");
    let program = folder.join("serve");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").expect("program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    std::fs::write(dir.join("model"), "words").expect("file");
    NativeRequest {
        folder,
        program: PathBuf::from("serve"),
        args: vec!["{files}/model".into()],
        files: vec![NativeFile {
            name: "model".into(),
            host: dir.join("model"),
        }],
        read_only: vec![],
        listen: false,
        gpu: false,
        socket: None,
        stderr: None,
    }
}

/// Writes one `#[test]` for each case of the contract, in a module `native_contract`, for the subject
/// that the first expression makes. A second argument, an attribute such as `#[ignore = "..."]`, is
/// put on every test, for adapters that need a real machine.
#[macro_export]
macro_rules! native_contract {
    ($subject:expr $(, #[$attribute:meta])?) => {
        mod native_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::native::Subject {
                $subject
            }

            #[test]
            $(#[$attribute])?
            fn a_program_runs_until_it_is_stopped() {
                $crate::native::a_program_runs_until_it_is_stopped(&subject());
            }
            #[test]
            $(#[$attribute])?
            fn a_dropped_program_frees_its_place_for_the_next() {
                $crate::native::a_dropped_program_frees_its_place_for_the_next(&subject());
            }
            #[test]
            fn a_request_that_breaks_a_rule_is_refused() {
                $crate::native::a_request_that_breaks_a_rule_is_refused(&subject());
            }
            #[test]
            $(#[$attribute])?
            fn a_socket_path_is_given_only_for_a_socket() {
                $crate::native::a_socket_path_is_given_only_for_a_socket(&subject());
            }
            #[test]
            $(#[$attribute])?
            fn a_programs_standard_error_goes_to_the_callers_file_as_it_runs() {
                $crate::native::a_programs_standard_error_goes_to_the_callers_file_as_it_runs(
                    &subject(),
                );
            }
            #[test]
            $(#[$attribute])?
            fn a_program_serves_on_its_socket_until_it_is_stopped() {
                $crate::native::a_program_serves_on_its_socket_until_it_is_stopped(&subject());
            }
        }
    };
}

/// A program runs until it is stopped, and then has ended.
pub fn a_program_runs_until_it_is_stopped(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let mut service = subject
        .confiner()
        .start(&subject.request(dir.path()))
        .expect("it starts")
        .service;
    assert_eq!(service.state().unwrap(), ServiceState::Running);
    service.stop().expect("it stops");
    assert!(matches!(service.state().unwrap(), ServiceState::Exited(_)));
}

/// Programs dropped one after another never run out of places: each drop frees its own.
pub fn a_dropped_program_frees_its_place_for_the_next(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let request = subject.request(dir.path());
    let confiner = subject.confiner();
    for _ in 0..6 {
        let service = confiner.start(&request).expect("it starts");
        drop(service);
    }
}

/// A program outside its folder is refused with `policy_invalid`, and nothing starts.
pub fn a_request_that_breaks_a_rule_is_refused(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let mut request = subject.request(dir.path());
    request.program = PathBuf::from("../outside");
    match subject.confiner().start(&request) {
        Err(error) => assert_eq!(error.code(), ErrorCode::PolicyInvalid),
        Ok(_) => panic!("a request that breaks a rule started"),
    }
}

/// A request without a socket gets no path; one with a socket gets an absolute path, no longer than
/// a socket's path may be. The path is named for the run, not for the socket.
pub fn a_socket_path_is_given_only_for_a_socket(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let confiner = subject.confiner();
    let mut request = subject.request(dir.path());
    let plain = confiner.start(&request).expect("it starts");
    assert_eq!(plain.socket, None);
    drop(plain);
    request.socket = Some("contract.sock".into());
    let serving = confiner.start(&request).expect("it starts");
    let path = serving.socket.clone().expect("a socket path");
    assert!(
        ampoule_sandbox::is_absolute_text(&path.to_string_lossy()),
        "{}",
        path.display()
    );
    assert!(path.as_os_str().len() <= ampoule_sandbox::MAX_SOCKET_PATH_BYTES);
}

/// A program with a socket serves on it: the caller connects through the path it was given and
/// reads what the program wrote. Once the program is stopped, the path is gone.
pub fn a_program_serves_on_its_socket_until_it_is_stopped(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let Some(request) = subject.serving(dir.path()) else {
        return;
    };
    let mut run = subject.confiner().start(&request).expect("it starts");
    let path = run.socket.clone().expect("a socket path");
    let read = connect_and_read(&path, &mut run);
    assert_eq!(read, SERVED, "{}", String::from_utf8_lossy(&read));
    run.service.stop().expect("it stops");
    assert!(
        std::fs::symlink_metadata(&path).is_err(),
        "the socket's path outlived the program"
    );
}

/// A program's standard error is appended to the caller's file while it runs, after what the file
/// held (ADR 0041).
pub fn a_programs_standard_error_goes_to_the_callers_file_as_it_runs(subject: &dyn Subject) {
    let dir = tempfile::tempdir().unwrap();
    let Some(mut request) = subject.serving(dir.path()) else {
        return;
    };
    let log = dir.path().join("server.log");
    std::fs::write(&log, "before\n").unwrap();
    request.stderr = Some(log.clone());
    let mut run = subject.confiner().start(&request).expect("it starts");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let written = std::fs::read_to_string(&log).unwrap();
        assert!(written.starts_with("before\n"), "{written}");
        if written.len() > "before\n".len() {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "nothing was written while it ran"
        );
        assert_eq!(run.service.state().unwrap(), ServiceState::Running);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    run.service.stop().expect("it stops");
}

#[cfg(unix)]
fn connect_and_read(path: &Path, run: &mut NativeRun) -> Vec<u8> {
    use std::io::Read;
    use std::time::{Duration, Instant};
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        match std::os::unix::net::UnixStream::connect(path) {
            Ok(mut stream) => {
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut read = vec![0; SERVED.len()];
                stream.read_exact(&mut read).expect("what it served");
                return read;
            }
            Err(error) => {
                let tail = String::from_utf8_lossy(&run.service.tail().unwrap()).into_owned();
                assert!(
                    Instant::now() < until,
                    "no connection to {}: {error}; {tail}",
                    path.display()
                );
                assert_eq!(
                    run.service.state().unwrap(),
                    ServiceState::Running,
                    "{tail}"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

#[cfg(not(unix))]
fn connect_and_read(_path: &Path, _run: &mut NativeRun) -> Vec<u8> {
    panic!("a socket is tested on Unix only")
}

#[cfg(test)]
mod tests {
    struct Fake;

    impl super::Subject for Fake {
        fn confiner(&self) -> Box<dyn ampoule_sandbox::Confiner> {
            Box::new(super::FakeConfiner::default())
        }
        fn request(&self, dir: &std::path::Path) -> ampoule_sandbox::NativeRequest {
            super::sleeping_program(dir)
        }
        fn serving(&self, _dir: &std::path::Path) -> Option<ampoule_sandbox::NativeRequest> {
            None
        }
    }

    crate::native_contract!(Fake);

    #[test]
    fn a_confiner_that_cannot_start_says_so() {
        use ampoule_sandbox::Confiner;
        let dir = tempfile::tempdir().unwrap();
        let failing = super::FakeConfiner {
            cannot_start: true,
            ..Default::default()
        };
        match failing.start(&super::sleeping_program(dir.path())) {
            Err(error) => assert_eq!(error.code(), ampoule_sandbox::ErrorCode::SandboxUnavailable),
            Ok(_) => panic!("started"),
        }
    }
}

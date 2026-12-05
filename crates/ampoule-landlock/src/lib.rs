//! The engine sandbox of ampoule on Linux (ADR 0018): [`Landlock`] implements the core's
//! [`Confiner`] with the helper `ampoule-confine`, which confines itself with Landlock and seccomp
//! and becomes the engine. Nothing is copied: the engine runs from its folder and reads its files in
//! place. A run has a folder of its own, removed when the engine stops. On other systems every start
//! is refused as unsupported.
//!
//! The helper is started through the supervisor's [`Program`] port, so this crate starts no process
//! of its own.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

pub mod helper;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ampoule::{Error as RunError, Program, Reading, Service, ServiceState, Start, Stderr, Stopped};
use ampoule_sandbox::{Confiner, EngineRequest, Error};

use helper::{Policy, LOWEST_ABI};

/// The system's folders a program needs to start and to load its libraries: read and execute.
pub const SYSTEM_EXEC: &[&str] = &["/usr", "/lib", "/lib64", "/bin", "/sbin"];

/// The system's folders a program reads: its settings.
pub const SYSTEM_READ: &[&str] = &["/etc"];

/// The devices every engine may use, and the GPU's, where they exist.
pub const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
    "/dev/dri",
    "/dev/kfd",
    "/dev/nvidiactl",
    "/dev/nvidia-uvm",
    "/dev/nvidia0",
];

/// Runs engines under Landlock and seccomp.
pub struct Landlock {
    program: Box<dyn Program>,
    helper: PathBuf,
    runs: PathBuf,
    abi: u8,
}

impl Landlock {
    /// A confiner that starts the helper `helper` through `program`, with each run's folder under
    /// `runs` (`~/.chrysopoet/ampoule/engine-runs`).
    pub fn new(
        program: Box<dyn Program>,
        helper: impl Into<PathBuf>,
        runs: impl Into<PathBuf>,
    ) -> Landlock {
        Landlock {
            program,
            helper: helper.into(),
            runs: runs.into(),
            abi: LOWEST_ABI,
        }
    }

    /// Asks the helper for a higher Landlock ABI than it needs. Tests use it to see the helper refuse
    /// on a kernel that does not have it.
    pub fn with_required_abi(mut self, abi: u8) -> Landlock {
        self.abi = abi;
        self
    }

    /// The helper's policy for `request`, with the run's folder `run`.
    pub fn policy(&self, request: &EngineRequest, run: &Path) -> Policy {
        let existing = |paths: &[&str]| -> Vec<String> {
            paths
                .iter()
                .filter(|path| Path::new(path).exists())
                .map(|path| path.to_string())
                .collect()
        };
        let text = |path: &Path| path.display().to_string();
        let mut read = existing(SYSTEM_READ);
        read.push("/proc/self".to_string());
        for file in &request.files {
            read.push(text(
                &fs::canonicalize(&file.host).unwrap_or_else(|_| file.host.clone()),
            ));
        }
        read.extend(request.read_only.iter().map(|folder| text(folder)));
        let mut exec = existing(SYSTEM_EXEC);
        exec.push(text(&request.engine));
        Policy {
            abi: self.abi,
            exec,
            read,
            write: vec![text(run)],
            devices: existing(DEVICES),
            serves: request.serves,
            program: text(&request.engine.join(&request.program)),
            args: request.args_with_files(&run.join("files")),
        }
    }

    /// Makes a folder for one run, with `files` (a link to each file, under its name) and `home`.
    fn make_run(&self, request: &EngineRequest) -> io::Result<PathBuf> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let run = self.runs.join(format!(
            "{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::SeqCst)
        ));
        if run.exists() {
            fs::remove_dir_all(&run)?;
        }
        fs::create_dir_all(run.join("files"))?;
        fs::create_dir_all(run.join("home/tmp"))?;
        for file in &request.files {
            link(&file.host, &run.join("files").join(&file.name))?;
        }
        Ok(run)
    }
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::canonicalize(target)?, at)
}

#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

impl Confiner for Landlock {
    fn start(&self, request: &EngineRequest) -> Result<Box<dyn Service>, Error> {
        request.validate()?;
        if !cfg!(target_os = "linux") {
            return Err(Error::SandboxUnsupported {
                reason: "the Landlock engine sandbox is Linux only",
            });
        }
        let run = self.make_run(request).map_err(Error::WorkspaceFailed)?;
        let policy = self.policy(request, &run);
        let home = run.join("home");
        let start = Start::new(self.helper.as_os_str())
            .args(policy.to_args())
            .clear_env()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home.as_os_str())
            .env("TMPDIR", home.join("tmp").as_os_str())
            .stderr(Stderr::Tail);
        match self.program.start(&start) {
            Ok(service) => Ok(Box::new(Confined { service, run })),
            Err(error) => {
                let _ = fs::remove_dir_all(&run);
                Err(Error::SandboxUnavailable {
                    missing: "the engine under its helper".to_string(),
                    source: io::Error::other(error.to_string()),
                })
            }
        }
    }
}

/// An engine running confined. Stopping or dropping it removes the run's folder.
struct Confined {
    service: Box<dyn Service>,
    run: PathBuf,
}

impl Service for Confined {
    fn state(&mut self) -> Result<ServiceState, RunError> {
        self.service.state()
    }

    fn memory(&mut self) -> Result<Option<Reading>, RunError> {
        self.service.memory()
    }

    fn tail(&mut self) -> Result<Vec<u8>, RunError> {
        self.service.tail()
    }

    fn stop(&mut self) -> Result<Stopped, RunError> {
        let stopped = self.service.stop();
        let _ = fs::remove_dir_all(&self.run);
        stopped
    }
}

impl Drop for Confined {
    fn drop(&mut self) {
        let _ = self.service.stop();
        let _ = fs::remove_dir_all(&self.run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampoule_sandbox::EngineFile;

    #[test]
    fn the_policy_grants_the_engine_its_files_its_run_and_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("engine");
        fs::create_dir_all(&engine).unwrap();
        let model = dir.path().join("model");
        fs::write(&model, "").unwrap();
        let request = EngineRequest {
            engine: engine.clone(),
            program: PathBuf::from("serve"),
            args: vec!["{files}/model".into()],
            files: vec![EngineFile {
                name: "model".into(),
                host: model.clone(),
            }],
            read_only: vec![PathBuf::from("/opt/lib")],
            serves: false,
        };
        let landlock = Landlock::new(Box::new(ampoule_testkit::Fake::default()), "/h", "/runs");
        let run = Path::new("/runs/1");
        let policy = landlock.policy(&request, run);
        assert!(policy.exec.contains(&engine.display().to_string()));
        assert!(policy
            .read
            .contains(&fs::canonicalize(&model).unwrap().display().to_string()));
        assert!(policy.read.contains(&"/opt/lib".to_string()));
        assert!(policy.read.contains(&"/proc/self".to_string()));
        assert_eq!(policy.write, ["/runs/1"]);
        assert!(!policy
            .read
            .iter()
            .any(|path| path == "/tmp" || path == "/proc"));
        assert!(!policy.serves);
        assert_eq!(policy.program, engine.join("serve").display().to_string());
        assert_eq!(policy.args, ["/runs/1/files/model"]);
        assert!(policy
            .devices
            .iter()
            .all(|device| device.starts_with("/dev/")));
    }
}

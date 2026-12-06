//! The native sandbox of ampoule on macOS (ADR 0017, ADR 0021): [`AppSandbox`] implements the core's
//! [`Confiner`] with a pool of App Sandbox helpers that it makes, signs ad hoc and reuses. Each slot
//! of a pool is a folder with a copy of the helper `ampoule-cell`, whose embedded bundle identifier
//! is the slot's, signed with the entitlements the program needs. A start empties the slot's
//! container, clones the program's folder beside the helper and its files into the container, and
//! starts the helper, which becomes the program, working in its container. The App Sandbox cannot
//! withhold the GPU: a program opens Metal whatever it is signed with. Nor can it withhold a socket
//! in the container (ADR 0046): a request's socket is bound there, and the caller connects through a
//! link in an owner-only folder. On other systems every start is refused as unsupported.
//!
//! Every program it needs (`codesign`, `cp`, the helper) is started through the supervisor's
//! [`Program`] port, so this crate starts no process of its own.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use ampoule::{Error as RunError, Program, Reading, Service, ServiceState, Start, Stderr, Stopped};
use ampoule_sandbox::{Confiner, Error, NativeRequest, NativeRun, SocketLink};
use sha2::{Digest, Sha256};

/// The bundle identifier embedded in the built helper, which each slot's copy replaces with its own
/// of the same length.
pub const PLACEHOLDER_IDENTIFIER: &str = "org.chrysopoet.ampoule.cell.00000000.00";

/// The slots of a pool: the most programs of one profile that run at once, and the most containers
/// the profile leaves.
pub const SLOTS: usize = 4;

/// How long a start waits for a free slot.
pub const WAIT_FOR_SLOT: Duration = Duration::from_secs(30);

/// Runs programs under the App Sandbox, from pools of helpers in a folder of its own.
pub struct AppSandbox {
    program: Box<dyn Program>,
    cell: PathBuf,
    cells: PathBuf,
    real_home: PathBuf,
    sockets: PathBuf,
    pool: String,
}

impl AppSandbox {
    /// A sandbox whose helpers are copies of the built helper `cell`, kept under `cells`
    /// (`~/.chrysopoet/ampoule/cells`), for the user whose real home folder is `real_home`, with the
    /// links to sockets in `sockets` (`~/.chrysopoet/ampoule/sockets`). `program` starts every
    /// process it needs.
    pub fn new(
        program: Box<dyn Program>,
        cell: impl Into<PathBuf>,
        cells: impl Into<PathBuf>,
        real_home: impl Into<PathBuf>,
        sockets: impl Into<PathBuf>,
    ) -> AppSandbox {
        AppSandbox {
            program,
            cell: cell.into(),
            cells: cells.into(),
            real_home: real_home.into(),
            sockets: sockets.into(),
            pool: String::new(),
        }
    }

    /// Names the pools of this sandbox, so their bundle identifiers, and their containers, are apart
    /// from other pools with the same entitlements. Tests use it.
    pub fn with_pool_name(mut self, name: impl Into<String>) -> AppSandbox {
        self.pool = name.into();
        self
    }

    /// The bundle identifier of a slot of the profile with these entitlements.
    pub fn identifier(&self, entitlements: &str, slot: usize) -> String {
        format!(
            "{CELL_PREFIX}{}.{slot:02}",
            profile(&self.pool, entitlements)
        )
    }

    /// The container of a bundle identifier, where its sandbox lets it write.
    pub fn container(&self, identifier: &str) -> PathBuf {
        self.real_home
            .join("Library/Containers")
            .join(identifier)
            .join("Data")
    }

    fn run(&self, start: Start, what: &str) -> Result<(), Error> {
        let unavailable = |source| Error::SandboxUnavailable {
            missing: what.to_string(),
            source,
        };
        let done = self
            .program
            .execute(&start.stderr(Stderr::Tail), Some(Duration::from_secs(120)))
            .map_err(|error| unavailable(io::Error::other(error.to_string())))?;
        if done.code == Some(0) {
            Ok(())
        } else {
            Err(unavailable(io::Error::other(format!(
                "exit {:?}: {}",
                done.code,
                String::from_utf8_lossy(&done.stderr_tail).trim()
            ))))
        }
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), Error> {
        let done = self
            .program
            .execute(
                &Start::new("/bin/cp")
                    .args(["-c", "-R", "-p"])
                    .arg(from.as_os_str())
                    .arg(to.as_os_str())
                    .stderr(Stderr::Tail),
                Some(Duration::from_secs(600)),
            )
            .map_err(|error| Error::WorkspaceCloneFailed(io::Error::other(error.to_string())))?;
        if done.code == Some(0) {
            Ok(())
        } else {
            Err(Error::WorkspaceCloneFailed(io::Error::other(format!(
                "{} could not be cloned: {}",
                from.display(),
                String::from_utf8_lossy(&done.stderr_tail).trim()
            ))))
        }
    }

    /// Takes a free slot of the profile, waiting up to [`WAIT_FOR_SLOT`] for one.
    fn take_slot(&self, profile_dir: &Path) -> Result<(usize, PathBuf, File), Error> {
        let failed = |source| Error::SandboxUnavailable {
            missing: "a slot of the helpers' pool".to_string(),
            source,
        };
        let until = Instant::now() + WAIT_FOR_SLOT;
        loop {
            for slot in 0..SLOTS {
                let dir = profile_dir.join(format!("{slot:02}"));
                fs::create_dir_all(&dir).map_err(failed)?;
                let lock = File::create(dir.join("lock")).map_err(failed)?;
                match lock.try_lock() {
                    Ok(()) => return Ok((slot, dir, lock)),
                    Err(fs::TryLockError::WouldBlock) => continue,
                    Err(fs::TryLockError::Error(error)) => return Err(failed(error)),
                }
            }
            if Instant::now() >= until {
                return Err(failed(io::Error::other(format!(
                    "all {SLOTS} slots stayed busy for {}s",
                    WAIT_FOR_SLOT.as_secs()
                ))));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Makes the slot's helper, unless it is there with this identifier and these entitlements: a
    /// copy of the built helper with the identifier in place of the placeholder, signed, and run once
    /// so the system makes its container.
    fn make_helper(&self, dir: &Path, identifier: &str, entitlements: &str) -> Result<(), Error> {
        let signed = dir.join("signed");
        let wanted = format!("{identifier}\n{entitlements}");
        if fs::read_to_string(&signed).ok().as_deref() == Some(wanted.as_str()) {
            return Ok(());
        }
        let failed = |source| Error::SandboxUnavailable {
            missing: "the App Sandbox helper".to_string(),
            source,
        };
        let built = fs::read(&self.cell).map_err(failed)?;
        let patched = with_identifier(&built, identifier).map_err(failed)?;
        let helper = dir.join("ampoule-cell");
        let temporary = dir.join("ampoule-cell.tmp");
        fs::write(&temporary, patched).map_err(failed)?;
        set_executable(&temporary).map_err(failed)?;
        fs::rename(&temporary, &helper).map_err(failed)?;
        let plist = dir.join("entitlements.plist");
        fs::write(&plist, entitlements).map_err(failed)?;
        self.run(
            Start::new("/usr/bin/codesign")
                .args(["-s", "-", "-f", "--entitlements"])
                .arg(plist.as_os_str())
                .arg(helper.as_os_str()),
            "a signature for the App Sandbox helper",
        )?;
        self.run(
            Start::new(helper.as_os_str())
                .arg("--denied")
                .arg(self.real_home.as_os_str())
                .args(["--", "/usr/bin/true"]),
            "an App Sandbox helper that is confined",
        )?;
        fs::write(&signed, wanted).map_err(failed)
    }
}

impl Confiner for AppSandbox {
    fn start(&self, request: &NativeRequest) -> Result<NativeRun, Error> {
        request.validate()?;
        if !cfg!(target_os = "macos") {
            return Err(Error::SandboxUnsupported {
                reason: "the App Sandbox native sandbox is macOS only",
            });
        }
        let entitlements = entitlements(request);
        let profile_dir = self.cells.join(profile(&self.pool, &entitlements));
        let (slot, dir, lock) = self.take_slot(&profile_dir)?;
        let identifier = self.identifier(&entitlements, slot);
        self.make_helper(&dir, &identifier, &entitlements)?;
        let container = self.container(&identifier);
        // The link is named for the slot, which one run holds at a time.
        let socket = match &request.socket {
            Some(name) => Some(SocketLink::make(
                &self.sockets,
                &format!("{}.sock", &identifier[CELL_PREFIX.len()..]),
                &container.join(name),
            )?),
            None => None,
        };
        let folder = dir.join("folder");
        let failed = Error::WorkspaceFailed;
        empty(&container).map_err(failed)?;
        remove(&folder).map_err(failed)?;
        self.copy(&request.folder, &folder)?;
        let files = container.join("files");
        fs::create_dir_all(&files).map_err(failed)?;
        for file in &request.files {
            self.copy(&file.host, &files.join(&file.name))?;
        }
        let start = Start::new(dir.join("ampoule-cell").as_os_str())
            .arg("--denied")
            .arg(self.real_home.as_os_str())
            .arg("--")
            .arg(folder.join(&request.program).as_os_str())
            .args(request.program_args(&files))
            .dir(&container)
            .clear_env()
            .env("PATH", "/usr/bin:/bin")
            .stderr(match &request.stderr {
                Some(file) => Stderr::Append(file.clone()),
                None => Stderr::Tail,
            });
        let service = self
            .program
            .start(&start)
            .map_err(|error| Error::SandboxUnavailable {
                missing: "the program under its helper".to_string(),
                source: io::Error::other(error.to_string()),
            })?;
        Ok(NativeRun {
            socket: socket.as_ref().map(|link| link.path().to_path_buf()),
            service: Box::new(Confined {
                service,
                container,
                folder,
                socket,
                _lock: lock,
            }),
        })
    }

    /// The App Sandbox gives a confined program Metal whatever it is signed with (ADR 0021).
    fn can_withhold_gpu(&self) -> bool {
        false
    }

    /// The App Sandbox lets a confined program make a socket in its container whatever it is signed
    /// with (ADR 0046).
    fn can_withhold_socket(&self) -> bool {
        false
    }
}

/// What every slot's bundle identifier starts with.
const CELL_PREFIX: &str = "org.chrysopoet.ampoule.cell.";

/// A program running in a slot. Stopping or dropping it removes what the run left, and frees the
/// slot when the lock is dropped.
struct Confined {
    service: Box<dyn Service>,
    container: PathBuf,
    folder: PathBuf,
    socket: Option<SocketLink>,
    _lock: File,
}

impl Confined {
    fn clean(&mut self) {
        self.socket = None;
        let _ = empty(&self.container);
        let _ = remove(&self.folder);
    }
}

impl Service for Confined {
    fn pid(&mut self) -> Option<u32> {
        self.service.pid()
    }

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
        self.clean();
        stopped
    }
}

impl Drop for Confined {
    fn drop(&mut self) {
        let _ = self.service.stop();
        self.clean();
    }
}

/// The entitlements of a helper for `request`, as a property list: the App Sandbox, serving on the
/// network when the program listens, and a read-only exception for each read-only folder, by its path
/// and, when it differs, its real path.
pub fn entitlements(request: &NativeRequest) -> String {
    let mut keys = String::from("<key>com.apple.security.app-sandbox</key><true/>\n");
    if request.listen {
        keys.push_str("<key>com.apple.security.network.server</key><true/>\n");
    }
    if !request.read_only.is_empty() {
        keys.push_str(
            "<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array>",
        );
        for folder in &request.read_only {
            // The sandbox matches the real path, so a folder reached through a link (as `/var` is
            // on macOS) is granted by both its paths.
            let real = fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
            let mut paths = vec![folder.clone()];
            if real != *folder {
                paths.push(real);
            }
            for path in paths {
                let mut path = escape(&path.display().to_string());
                if !path.ends_with('/') {
                    path.push('/');
                }
                keys.push_str(&format!("<string>{path}</string>"));
            }
        }
        keys.push_str("</array>\n");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n{keys}</dict></plist>\n"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The name of a profile: the first eight hex digits of the SHA-256 of the pool's name and the
/// entitlements.
fn profile(pool: &str, entitlements: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(pool.as_bytes());
    hasher.update([0]);
    hasher.update(entitlements.as_bytes());
    hasher.finalize()[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The built helper with `identifier` in place of [`PLACEHOLDER_IDENTIFIER`], which must appear once
/// and have the identifier's length.
pub fn with_identifier(binary: &[u8], identifier: &str) -> io::Result<Vec<u8>> {
    let placeholder = PLACEHOLDER_IDENTIFIER.as_bytes();
    if identifier.len() != placeholder.len() {
        return Err(io::Error::other(format!(
            "the identifier {identifier} is not {} bytes long",
            placeholder.len()
        )));
    }
    let places: Vec<usize> = binary
        .windows(placeholder.len())
        .enumerate()
        .filter(|(_, window)| *window == placeholder)
        .map(|(at, _)| at)
        .collect();
    let [at] = places.as_slice() else {
        return Err(io::Error::other(format!(
            "the helper holds its placeholder identifier {} times, not once",
            places.len()
        )));
    };
    let mut patched = binary.to_vec();
    patched[*at..*at + placeholder.len()].copy_from_slice(identifier.as_bytes());
    Ok(patched)
}

/// Removes everything in `dir`, which stays. A folder that is not there is not an error.
fn empty(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        if fs::symlink_metadata(&path)?.is_dir() {
            fs::remove_dir_all(&path)?;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// Removes `path` and everything in it, if it is there.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_replaced_once_and_only_by_an_identifier_of_its_length() {
        let binary = [
            b"head ".as_slice(),
            PLACEHOLDER_IDENTIFIER.as_bytes(),
            b" tail",
        ]
        .concat();
        let identifier = "org.chrysopoet.ampoule.cell.0123abcd.03";
        let patched = with_identifier(&binary, identifier).unwrap();
        assert_eq!(
            patched,
            [b"head ".as_slice(), identifier.as_bytes(), b" tail"].concat()
        );
        assert!(with_identifier(&binary, "short").is_err());
        assert!(with_identifier(b"no placeholder", identifier).is_err());
        let twice = [binary.as_slice(), binary.as_slice()].concat();
        assert!(with_identifier(&twice, identifier).is_err());
    }

    fn request(listen: bool, read_only: Vec<PathBuf>) -> NativeRequest {
        NativeRequest {
            folder: PathBuf::from("/e"),
            program: PathBuf::from("serve"),
            args: vec![],
            files: vec![],
            read_only,
            listen,
            gpu: false,
            socket: None,
            stderr: None,
        }
    }

    /// A socket is bound in the container, which needs no entitlement: a request with one shares
    /// the helpers of one without, and gets no `network.server`.
    #[test]
    fn a_socket_signs_no_entitlement() {
        let mut serving = request(false, vec![]);
        serving.socket = Some("server.sock".into());
        assert_eq!(
            entitlements(&serving),
            entitlements(&request(false, vec![]))
        );
        assert!(!entitlements(&serving).contains("network.server"));
    }

    #[test]
    fn the_app_sandbox_cannot_withhold_the_socket() {
        let sandbox = AppSandbox::new(
            Box::new(ampoule_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        );
        assert!(!sandbox.can_withhold_socket());
    }

    #[test]
    fn the_app_sandbox_cannot_withhold_the_gpu() {
        let sandbox = AppSandbox::new(
            Box::new(ampoule_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        );
        assert!(!sandbox.can_withhold_gpu());
    }

    /// The GPU grant changes no entitlement, since none withholds Metal: a request with it shares
    /// the helpers of one without.
    #[test]
    fn the_gpu_grant_signs_no_other_entitlement() {
        let mut gpu = request(false, vec![]);
        gpu.gpu = true;
        assert_eq!(entitlements(&gpu), entitlements(&request(false, vec![])));
    }

    #[test]
    fn the_entitlements_hold_the_sandbox_and_only_what_the_request_needs() {
        let plain = entitlements(&request(false, vec![]));
        assert!(plain.contains("com.apple.security.app-sandbox"));
        assert!(!plain.contains("network.server"));
        assert!(!plain.contains("network.client"));
        assert!(!plain.contains("read-only"));
        let serving = entitlements(&request(true, vec![PathBuf::from("/opt/py<3>")]));
        assert!(serving.contains("com.apple.security.network.server"));
        assert!(serving.contains("<string>/opt/py&lt;3&gt;/</string>"));
        assert!(!serving.contains("network.client"));
    }

    #[test]
    fn an_identifier_has_the_placeholders_length_and_names_its_profile_and_slot() {
        let sandbox = AppSandbox::new(
            Box::new(ampoule_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        );
        let plain = entitlements(&request(false, vec![]));
        let id = sandbox.identifier(&plain, 3);
        assert_eq!(id.len(), PLACEHOLDER_IDENTIFIER.len());
        assert!(id.ends_with(".03"));
        assert_ne!(
            id,
            sandbox.identifier(&entitlements(&request(true, vec![])), 3)
        );
        let test_pool = AppSandbox::new(
            Box::new(ampoule_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        )
        .with_pool_name("test");
        assert_ne!(id, test_pool.identifier(&plain, 3));
        assert_eq!(
            sandbox.container(&id),
            PathBuf::from(format!("/Users/u/Library/Containers/{id}/Data"))
        );
    }
}

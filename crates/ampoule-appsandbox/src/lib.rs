//! The native sandbox of ampoule on macOS (ADR 0014, ADR 0018): [`AppSandbox`] implements the core's
//! [`Confiner`] with a pool of App Sandbox helpers that it makes, signs ad hoc and reuses. Each slot
//! of a pool is a folder with a copy of the helper `ampoule-cell`, whose embedded bundle identifier
//! is the slot's, signed with the entitlements the program needs. A start empties the slot's
//! container, links each file into it, and starts the helper, which becomes the program, working in
//! its container. Nothing is copied: the program's folder and its files are read in place (ADR 0042),
//! granted read-only. The App Sandbox cannot
//! withhold the GPU: a program opens Metal whatever it is signed with. Nor can it withhold a socket
//! in the container (ADR 0040): a request's socket is bound there, and the caller connects through a
//! link in an owner-only folder. On other systems every start is refused as unsupported.
//!
//! Every program it needs (`codesign`, the helper) is started through the supervisor's
//! [`Program`] port, so this crate starts no process of its own.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ampoule_sandbox::{check_in_place, Confiner, Error, NativeRequest, NativeRun, SocketLink};
use sequester::{
    Error as RunError, Program, Reading, Service, ServiceState, Start, Stderr, Stopped,
};
use sha2::{Digest, Sha256};

/// The bundle identifier embedded in the built helper, which each container's copy replaces with its
/// own of the same length (ADR 0014, ADR 0043).
pub const PLACEHOLDER_IDENTIFIER: &str = "org.chrysopoet.ampoule.cell.00000000.00000000";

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

    /// The bundle identifier of container `index` of the pool. It names the pool and the index, not a
    /// profile, so the helpers of every profile run in the same containers (ADR 0043).
    pub fn identifier(&self, index: usize) -> String {
        format!("{CELL_PREFIX}{}.{index:08x}", pool_hash(&self.pool))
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

    /// Takes an idle container of the pool, or the next one when all are busy (ADR 0043). The list has
    /// no cap, so a start never waits: it grows with the programs running at once, and a container
    /// is reused by any profile once its program has stopped.
    fn take_container(&self) -> Result<(usize, File), Error> {
        let failed = |source| Error::SandboxUnavailable {
            missing: "a container of the pool".to_string(),
            source,
        };
        let dir = self.cells.join("containers").join(pool_hash(&self.pool));
        fs::create_dir_all(&dir).map_err(failed)?;
        let mut index = 0;
        loop {
            let lock = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(dir.join(format!("{index:08x}")))
                .map_err(failed)?;
            match lock.try_lock() {
                Ok(()) => return Ok((index, lock)),
                Err(fs::TryLockError::WouldBlock) => index += 1,
                Err(fs::TryLockError::Error(error)) => return Err(failed(error)),
            }
        }
    }

    /// Makes the container's helper, unless it is there with this identifier and these entitlements: a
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

/// The user's id, which a run in place must own its folder by (ADR 0042). Windows has none, and its
/// adapter refuses every start before this is asked.
fn owner() -> u32 {
    #[cfg(unix)]
    {
        rustix::process::getuid().as_raw()
    }
    #[cfg(not(unix))]
    {
        0
    }
}

impl Confiner for AppSandbox {
    fn start(&self, request: &NativeRequest) -> Result<NativeRun, Error> {
        // The platform is answered first: a request that is wrong here is not the reason a run
        // cannot happen, and a Windows user must learn that the sandbox is absent (ADR 0076).
        if !cfg!(target_os = "macos") {
            return Err(Error::SandboxUnsupported {
                reason: "the App Sandbox native sandbox is macOS only",
            });
        }
        request.validate()?;
        check_in_place(request, owner())?;
        let entitlements = entitlements(request);
        let (index, lock) = self.take_container()?;
        let identifier = self.identifier(index);
        // The helper of this profile in this container: it carries the container's identifier.
        let dir = self
            .cells
            .join(profile(&self.pool, &entitlements))
            .join(format!("{index:08x}"));
        fs::create_dir_all(&dir).map_err(|source| Error::SandboxUnavailable {
            missing: "the App Sandbox helper".to_string(),
            source,
        })?;
        self.make_helper(&dir, &identifier, &entitlements)?;
        let container = self.container(&identifier);
        // The link is named for the container, which one run holds at a time (ADR 0043).
        let socket = match &request.socket {
            Some(name) => Some(SocketLink::make(
                &self.sockets,
                &format!("{}.sock", &identifier[CELL_PREFIX.len()..]),
                &container.join(name),
            )?),
            None => None,
        };
        // The program runs where its folder is (ADR 0042): the caller's folder is read in place and
        // never removed.
        let failed = Error::WorkspaceFailed;
        let folder = fs::canonicalize(&request.folder).map_err(failed)?;
        empty(&container).map_err(failed)?;
        let files = container.join("files");
        fs::create_dir_all(&files).map_err(failed)?;
        // Each file is a link to the caller's file, read in place (ADR 0042) under the read-only
        // exception the helper is signed with. Emptying the container removes the link, never
        // what it points at.
        for file in &request.files {
            let target = fs::canonicalize(&file.host).map_err(failed)?;
            link(&target, &files.join(&file.name)).map_err(failed)?;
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
                socket,
                lock: Some(lock),
            }),
        })
    }

    /// The App Sandbox gives a confined program Metal whatever it is signed with (ADR 0018).
    fn can_withhold_gpu(&self) -> bool {
        false
    }

    /// The App Sandbox lets a confined program make a socket in its container whatever it is signed
    /// with (ADR 0040).
    fn can_withhold_socket(&self) -> bool {
        false
    }
}

/// What every container's bundle identifier starts with.
const CELL_PREFIX: &str = "org.chrysopoet.ampoule.cell.";

/// A program running in a container. Stopping or dropping it empties the container, and frees it for
/// the next program when the lock is dropped (ADR 0043).
struct Confined {
    service: Box<dyn Service>,
    container: PathBuf,
    socket: Option<SocketLink>,
    /// The container's lock, given back to the free list when the program has stopped.
    lock: Option<File>,
}

impl Confined {
    fn clean(&mut self) {
        self.socket = None;
        let _ = empty(&self.container);
        self.lock = None;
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
/// network when the program listens, and a read-only exception for what is read in place (ADR 0042):
/// the program's folder, each read-only folder and each file, by its path and, when it differs, its
/// real path.
pub fn entitlements(request: &NativeRequest) -> String {
    let mut keys = String::from("<key>com.apple.security.app-sandbox</key><true/>\n");
    if request.listen {
        keys.push_str("<key>com.apple.security.network.server</key><true/>\n");
    }
    {
        keys.push_str(
            "<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array>",
        );
        // A folder is granted with what is in it, and a file as that file alone, the least the
        // program needs. A request's file may be a folder.
        let folders = std::iter::once(&request.folder)
            .chain(&request.read_only)
            .map(|folder| (folder, true));
        let files = request
            .files
            .iter()
            .map(|file| (&file.host, file.host.is_dir()));
        for (granted, folder) in folders.chain(files) {
            // The sandbox matches the real path, so a path reached through a link (as `/var` is on
            // macOS) is granted by both its paths.
            let real = fs::canonicalize(granted).unwrap_or_else(|_| granted.clone());
            let mut paths = vec![granted.clone()];
            if real != *granted {
                paths.push(real);
            }
            for path in paths {
                let mut path = escape(&path.display().to_string());
                if folder && !path.ends_with('/') {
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
/// The eight hex digits that name a pool in its bundle identifiers and its container list.
fn pool_hash(pool: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"pool\0");
    hasher.update(pool.as_bytes());
    hasher.finalize()[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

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

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

/// Not reached: a start on a system other than macOS is refused before any file is linked.
#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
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
    use ampoule_sandbox::NativeFile;

    #[test]
    fn the_placeholder_is_replaced_once_and_only_by_an_identifier_of_its_length() {
        let binary = [
            b"head ".as_slice(),
            PLACEHOLDER_IDENTIFIER.as_bytes(),
            b" tail",
        ]
        .concat();
        let identifier = "org.chrysopoet.ampoule.cell.0123abcd.00000003";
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
            Box::new(sequester_testkit::Fake::default()),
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
            Box::new(sequester_testkit::Fake::default()),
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
        // The program's own folder is read in place (ADR 0042), so it is always granted read-only.
        assert!(plain.contains("<string>/e/</string>"));
        assert!(!plain.contains("/opt/py"));
        let serving = entitlements(&request(true, vec![PathBuf::from("/opt/py<3>")]));
        assert!(serving.contains("com.apple.security.network.server"));
        assert!(serving.contains("<string>/opt/py&lt;3&gt;/</string>"));
        assert!(serving.contains("<string>/e/</string>"));
        assert!(!serving.contains("network.client"));
    }

    #[test]
    fn a_file_is_granted_as_itself_and_a_folder_of_files_with_what_is_in_it() {
        let dir = std::env::temp_dir().join(format!("ampoule-grant-{}", std::process::id()));
        fs::create_dir_all(dir.join("weights")).unwrap();
        fs::write(dir.join("model.gguf"), "").unwrap();
        let real = fs::canonicalize(&dir).unwrap();
        let mut asked = request(false, vec![]);
        asked.files = vec![
            NativeFile {
                name: "model".into(),
                host: dir.join("model.gguf"),
            },
            NativeFile {
                name: "weights".into(),
                host: dir.join("weights"),
            },
        ];
        let signed = entitlements(&asked);
        fs::remove_dir_all(&dir).unwrap();
        let model = real.join("model.gguf").display().to_string();
        let weights = real.join("weights").display().to_string();
        assert!(
            signed.contains(&format!("<string>{model}</string>")),
            "{signed}"
        );
        assert!(
            !signed.contains(&format!("<string>{model}/</string>")),
            "{signed}"
        );
        assert!(
            signed.contains(&format!("<string>{weights}/</string>")),
            "{signed}"
        );
        assert!(
            !signed.contains(&format!("<string>{}/</string>", real.display())),
            "{signed}"
        );
    }

    #[test]
    fn an_identifier_has_the_placeholders_length_and_names_its_pool_and_index() {
        let sandbox = AppSandbox::new(
            Box::new(sequester_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        );
        let id = sandbox.identifier(3);
        assert_eq!(id.len(), PLACEHOLDER_IDENTIFIER.len());
        assert!(id.ends_with(".00000003"), "{id}");
        assert_ne!(id, sandbox.identifier(4));
        let test_pool = AppSandbox::new(
            Box::new(sequester_testkit::Fake::default()),
            "/cell",
            "/cells",
            "/Users/u",
            "/sockets",
        )
        .with_pool_name("test");
        assert_ne!(id, test_pool.identifier(3));
        assert_eq!(
            sandbox.container(&id),
            PathBuf::from(format!("/Users/u/Library/Containers/{id}/Data"))
        );
    }

    #[test]
    fn the_free_list_gives_the_lowest_idle_container_and_grows_only_when_all_are_busy() {
        let dir = tempfile::tempdir().unwrap();
        let sandbox = AppSandbox::new(
            Box::new(sequester_testkit::Fake::default()),
            "/cell",
            dir.path(),
            "/Users/u",
            "/sockets",
        );
        let (zero, held_zero) = sandbox.take_container().unwrap();
        let (one, held_one) = sandbox.take_container().unwrap();
        assert_eq!(
            (zero, one),
            (0, 1),
            "two programs at once take two containers"
        );
        drop(held_zero);
        let (again, _held) = sandbox.take_container().unwrap();
        assert_eq!(
            again, 0,
            "an idle container is reused before a new one is made"
        );
        drop(held_one);
    }
}

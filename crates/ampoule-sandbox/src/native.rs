//! The native sandbox (ADR kvq7, ADR 5mmp, ADR 0018, ADR 0040): what a caller asks for when it runs
//! a program under the system's own sandbox, the rules a request must meet, the GPU and socket
//! grants, the link a caller connects to, and the port an adapter implements.

use std::io;
use std::path::{Component, Path, PathBuf};

use crate::{Error, PolicyProblem};

/// Stands, in a program's argument, for the folder where its files are, as the program sees it.
pub const FILES_PLACEHOLDER: &str = "{files}";

/// Stands, in a program's argument, for the path the program binds its socket at (ADR 0040): the
/// socket's name, relative to the program's working folder, which is the folder of the socket.
pub const SOCKET_PLACEHOLDER: &str = "{socket}";

/// The longest name of a socket (ADR 0040).
pub const MAX_SOCKET_NAME_BYTES: usize = 32;

/// The longest path of a Unix socket this system allows, without its ending zero byte: 103 on macOS,
/// 107 on Linux and Windows.
pub const MAX_SOCKET_PATH_BYTES: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// What a program is run with in the native sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeRequest {
    /// The program's folder: its programs and libraries. The adapter lets the program run it, in
    /// place or as a copy.
    pub folder: PathBuf,
    /// The program to run: a path inside `folder`.
    pub program: PathBuf,
    /// The program's arguments. [`FILES_PLACEHOLDER`] in an argument is replaced by the folder of the
    /// files, as the program sees it.
    pub args: Vec<String>,
    /// What the program reads, such as a model or an image: a name, and the host's file or folder.
    /// The adapter puts each in the files folder, under its name.
    pub files: Vec<NativeFile>,
    /// Absolute folders the program may read where they are, such as an interpreter's install.
    pub read_only: Vec<PathBuf>,
    /// Whether the program may listen on a TCP port of the loopback.
    pub listen: bool,
    /// Whether the program may use the GPU. Off by default; where the system cannot withhold the
    /// GPU, [`GpuGrant::enforced`] says so.
    pub gpu: bool,
    /// The name of a Unix socket the program may serve on (ADR 0040), in an owner-only folder.
    /// [`SOCKET_PLACEHOLDER`] in an argument is replaced by the path it binds, and the caller gets
    /// the path to connect to in [`NativeRun::socket`]. Independent of `listen`: a program with a
    /// socket and without `listen` has no TCP at all.
    pub socket: Option<String>,
    /// An absolute path of the caller's file that the program's standard error is appended to as
    /// it is written (ADR 0041), such as a server's log. `None`: ampoule keeps it, and only its tail
    /// can be read.
    pub stderr: Option<PathBuf>,
}

/// A program started in the native sandbox, and where its caller connects to it.
pub struct NativeRun {
    /// The program running. Stopping or dropping it ends the program and removes what the run left,
    /// the socket's link included.
    pub service: Box<dyn sequester::Service>,
    /// The path a caller connects to for the request's socket: a link in an owner-only folder to the
    /// socket the program binds. `None` for a request without a socket. ampoule does not wait for
    /// the program to bind it.
    pub socket: Option<PathBuf>,
}

/// What a run was granted of a socket, and whether the system could hold a program without one to
/// it (ADR 0040).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocketGrant {
    /// Whether the caller asked for a socket.
    pub granted: bool,
    /// Whether the system keeps a program without a socket from making one in its own folder: false
    /// on macOS, whose App Sandbox lets a program make one in its container.
    pub enforced: bool,
}

impl SocketGrant {
    /// The grant of `request` under `confiner`.
    pub fn of(request: &NativeRequest, confiner: &dyn Confiner) -> SocketGrant {
        SocketGrant {
            granted: request.socket.is_some(),
            enforced: confiner.can_withhold_socket(),
        }
    }
}

/// Fails with [`Error::SocketPathTooLong`] when `path` is longer than
/// [`MAX_SOCKET_PATH_BYTES`].
pub fn check_socket_path(path: &Path) -> Result<(), Error> {
    if path.as_os_str().len() > MAX_SOCKET_PATH_BYTES {
        return Err(Error::SocketPathTooLong {
            path: path.to_path_buf(),
            limit: MAX_SOCKET_PATH_BYTES,
        });
    }
    Ok(())
}

/// The link a caller connects to for a program's socket (ADR 0040): `<dir>/<name>`, pointing at the
/// socket in the run's folder. The folder is made owner-only. Dropping the link removes it.
#[derive(Debug)]
pub struct SocketLink {
    path: PathBuf,
}

impl SocketLink {
    /// Makes the link `<dir>/<name>` to `target`, replacing a link left there by an earlier run.
    /// Fails with [`Error::SocketPathTooLong`] before anything is made when the link's path is too
    /// long for a socket, and with [`Error::WorkspaceFailed`] when the folder or the link cannot be
    /// made.
    pub fn make(dir: &Path, name: &str, target: &Path) -> Result<SocketLink, Error> {
        let path = dir.join(name);
        check_socket_path(&path)?;
        private_dir(dir).map_err(Error::WorkspaceFailed)?;
        match std::fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(Error::WorkspaceFailed(error))
            }
            _ => {}
        }
        symlink(target, &path).map_err(Error::WorkspaceFailed)?;
        Ok(SocketLink { path })
    }

    /// The link's path, which a caller connects to.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SocketLink {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Makes `dir`, and its missing parents, and makes `dir` owner-only (`0700`) whether it was there
/// or not.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(unix)]
fn symlink(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn symlink(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

/// A file or folder a program reads, by the name it has in the files folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFile {
    /// Its name in the files folder: letters, digits, `.`, `_` and `-`, not `.` or `..`.
    pub name: String,
    /// The host's file or folder.
    pub host: PathBuf,
}

/// What a run was granted of the GPU, and whether the system could hold the program to it
/// (ADR 0018). A caller sees the difference between a grant and a guarantee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuGrant {
    /// What the caller asked for: [`NativeRequest::gpu`].
    pub granted: bool,
    /// Whether the system can withhold the GPU, so that the grant holds: false on macOS, whose App
    /// Sandbox gives every program Metal.
    pub enforced: bool,
}

impl GpuGrant {
    /// The grant of `request` under `confiner`.
    pub fn of(request: &NativeRequest, confiner: &dyn Confiner) -> GpuGrant {
        GpuGrant {
            granted: request.gpu,
            enforced: confiner.can_withhold_gpu(),
        }
    }
}

impl NativeRequest {
    /// Checks the request: the folder exists, the program is a relative path that stays inside
    /// it and exists, each file has a valid name used once and exists, and each read-only folder is
    /// absolute and exists. Fails with [`Error::PolicyInvalid`].
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |problem| Err(Error::PolicyInvalid(problem));
        if !self.folder.is_dir() {
            return invalid(PolicyProblem::FolderMissing(self.folder.clone()));
        }
        // A leading `./` names the same folder entry, so it is accepted; `..`, a root or a prefix is not,
        // and a path with no name in it (`./`) is not a program.
        let stays_inside = self
            .program
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
            && self
                .program
                .components()
                .any(|part| matches!(part, Component::Normal(_)));
        if !stays_inside {
            return invalid(PolicyProblem::NativeProgram(self.program.clone()));
        }
        if !self.folder.join(&self.program).is_file() {
            return invalid(PolicyProblem::FolderMissing(
                self.folder.join(&self.program),
            ));
        }
        let mut seen: Vec<&str> = Vec::new();
        for file in &self.files {
            if !is_file_name(&file.name) || seen.contains(&file.name.as_str()) {
                return invalid(PolicyProblem::NativeFileName(file.name.clone()));
            }
            seen.push(&file.name);
            if !file.host.exists() {
                return invalid(PolicyProblem::FolderMissing(file.host.clone()));
            }
        }
        for folder in &self.read_only {
            if !crate::is_absolute_text(&folder.to_string_lossy()) {
                return invalid(PolicyProblem::BadGrantPath(folder.display().to_string()));
            }
            if !folder.is_dir() {
                return invalid(PolicyProblem::FolderMissing(folder.clone()));
            }
        }
        if let Some(file) = &self.stderr {
            if !crate::is_absolute_text(&file.to_string_lossy()) {
                return invalid(PolicyProblem::BadGrantPath(file.display().to_string()));
            }
            match file.parent() {
                Some(folder) if folder.is_dir() => {}
                _ => return invalid(PolicyProblem::FolderMissing(file.clone())),
            }
        }
        match &self.socket {
            Some(name) if !is_file_name(name) || name.len() > MAX_SOCKET_NAME_BYTES => {
                return invalid(PolicyProblem::NativeSocketName(name.clone()));
            }
            None if self.args.iter().any(|arg| arg.contains(SOCKET_PLACEHOLDER)) => {
                return invalid(PolicyProblem::NativeSocketName(SOCKET_PLACEHOLDER.into()));
            }
            _ => {}
        }
        Ok(())
    }

    /// The arguments with [`FILES_PLACEHOLDER`] replaced by `files`, the folder of the files as the
    /// program sees it, and [`SOCKET_PLACEHOLDER`] by the socket's name, the path the program binds
    /// from its working folder.
    pub fn program_args(&self, files: &Path) -> Vec<String> {
        let files = files.display().to_string();
        let socket = self.socket.as_deref().unwrap_or_default();
        self.args
            .iter()
            .map(|arg| {
                arg.replace(FILES_PLACEHOLDER, &files)
                    .replace(SOCKET_PLACEHOLDER, socket)
            })
            .collect()
    }
}

/// Checks that a program can run in place (ADR 0042): its folder and the program are owned by
/// `owner` and not writable by group or others, and every folder above the folder, after links are
/// followed, is owned by `owner` or by root and is not writable by group or others, unless it is
/// sticky (as `/tmp` is: another user cannot rename or remove an entry the owner made in it). Returns
/// the first path that fails, or `None`. The adapter gives `owner` as its user's id.
///
/// Not checked: the files inside the folder other than the program. A file of another owner inside
/// an owned, private folder is not seen; the folder's entries cannot be replaced by another user.
#[cfg(unix)]
pub fn in_place_problem(folder: &Path, program: &Path, owner: u32) -> io::Result<Option<PathBuf>> {
    use std::os::unix::fs::MetadataExt;
    let folder = std::fs::canonicalize(folder)?;
    let private = |meta: &std::fs::Metadata| meta.uid() == owner && meta.mode() & 0o022 == 0;
    let program_path = folder.join(program);
    if !private(&std::fs::metadata(&program_path)?) {
        return Ok(Some(program_path));
    }
    if !private(&std::fs::metadata(&folder)?) {
        return Ok(Some(folder));
    }
    for above in folder.ancestors().skip(1) {
        let meta = std::fs::metadata(above)?;
        let trusted = meta.uid() == owner || meta.uid() == 0;
        let shared = meta.mode() & 0o022 != 0;
        let sticky = meta.mode() & 0o1000 != 0;
        if !trusted || (shared && !sticky) {
            return Ok(Some(above.to_path_buf()));
        }
    }
    Ok(None)
}

/// On systems without Unix permissions, a folder cannot be checked, so a run in place is refused as a
/// failure of the workspace: the native sandboxes that run in place are Unix only.
#[cfg(not(unix))]
pub fn in_place_problem(
    folder: &Path,
    _program: &Path,
    _owner: u32,
) -> io::Result<Option<PathBuf>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("running {} in place needs unix", folder.display()),
    ))
}

/// Refuses a request that runs in place when [`in_place_problem`] finds a path another user could
/// change, as [`Error::PolicyInvalid`]; a check that cannot be made is a failure of the workspace.
pub fn check_in_place(request: &NativeRequest, owner: u32) -> Result<(), Error> {
    match in_place_problem(&request.folder, &request.program, owner) {
        Ok(None) => Ok(()),
        Ok(Some(path)) => Err(Error::PolicyInvalid(PolicyProblem::NativeNotPrivate(path))),
        Err(error) => Err(Error::WorkspaceFailed(error)),
    }
}

fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Runs programs confined. An adapter implements it with each system's own sandbox.
pub trait Confiner {
    /// Starts the program of `request`, confined, after [`NativeRequest::validate`], in the folder of
    /// its socket. The run's service is the program running; stopping or dropping it ends the
    /// program and removes what the run left.
    fn start(&self, request: &NativeRequest) -> Result<NativeRun, Error>;

    /// Whether this sandbox keeps a program without [`NativeRequest::gpu`] from the GPU.
    fn can_withhold_gpu(&self) -> bool;

    /// Whether this sandbox keeps a program without [`NativeRequest::socket`] from making a socket
    /// in its own folder.
    fn can_withhold_socket(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(dir: &Path) -> NativeRequest {
        std::fs::create_dir_all(dir.join("folder/bin")).unwrap();
        std::fs::write(dir.join("folder/bin/serve"), "").unwrap();
        std::fs::write(dir.join("model.gguf"), "").unwrap();
        NativeRequest {
            folder: dir.join("folder"),
            program: PathBuf::from("bin/serve"),
            args: vec!["--model".into(), "{files}/model.gguf".into()],
            files: vec![NativeFile {
                name: "model.gguf".into(),
                host: dir.join("model.gguf"),
            }],
            read_only: vec![],
            listen: true,
            gpu: false,
            socket: None,
            stderr: None,
        }
    }

    fn problem(request: &NativeRequest) -> PolicyProblem {
        match request.validate() {
            Err(Error::PolicyInvalid(problem)) => problem,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_request_of_existing_files_inside_the_folder_is_valid() {
        let dir = tempfile_dir();
        assert!(request(dir.path()).validate().is_ok());
    }

    #[test]
    fn a_program_named_with_a_leading_dot_slash_is_valid() {
        let dir = tempfile_dir();
        let mut dotted = request(dir.path());
        dotted.program = PathBuf::from("./bin/serve");
        assert!(dotted.validate().is_ok());
    }

    #[test]
    fn a_program_outside_the_folder_or_missing_is_refused() {
        let dir = tempfile_dir();
        for program in ["", "/bin/sh", "../escape", "bin/../../x", "./../x", "./"] {
            let mut bad = request(dir.path());
            bad.program = PathBuf::from(program);
            assert_eq!(
                problem(&bad),
                PolicyProblem::NativeProgram(program.into()),
                "{program:?}"
            );
        }
        let mut missing = request(dir.path());
        missing.program = PathBuf::from("bin/none");
        assert!(matches!(problem(&missing), PolicyProblem::FolderMissing(_)));
    }

    #[test]
    fn a_bad_or_repeated_file_name_is_refused() {
        let dir = tempfile_dir();
        for name in ["", ".", "..", "a/b", "a b", "é"] {
            let mut bad = request(dir.path());
            bad.files[0].name = name.into();
            assert_eq!(
                problem(&bad),
                PolicyProblem::NativeFileName(name.into()),
                "{name:?}"
            );
        }
        let mut twice = request(dir.path());
        twice.files.push(twice.files[0].clone());
        assert_eq!(
            problem(&twice),
            PolicyProblem::NativeFileName("model.gguf".into())
        );
    }

    #[test]
    fn a_missing_file_or_folder_and_a_relative_read_only_folder_are_refused() {
        let dir = tempfile_dir();
        let mut file = request(dir.path());
        file.files[0].host = dir.path().join("none");
        assert!(matches!(problem(&file), PolicyProblem::FolderMissing(_)));
        let mut folder = request(dir.path());
        folder.folder = dir.path().join("none");
        assert!(matches!(problem(&folder), PolicyProblem::FolderMissing(_)));
        let mut relative = request(dir.path());
        relative.read_only = vec![PathBuf::from("lib")];
        assert!(matches!(problem(&relative), PolicyProblem::BadGrantPath(_)));
    }

    #[test]
    fn a_stderr_file_must_be_absolute_in_a_folder_that_exists() {
        let dir = tempfile_dir();
        let mut logged = request(dir.path());
        logged.stderr = Some(dir.path().join("server.log"));
        assert!(logged.validate().is_ok());
        logged.stderr = Some(PathBuf::from("server.log"));
        assert!(matches!(problem(&logged), PolicyProblem::BadGrantPath(_)));
        logged.stderr = Some(dir.path().join("none/server.log"));
        assert!(matches!(problem(&logged), PolicyProblem::FolderMissing(_)));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_runs_in_place_only_from_a_path_no_other_user_can_change() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let set = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let dir = tempfile_dir();
        let folder = dir.path().join("folder");
        let program = Path::new("bin/serve");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::write(folder.join(program), "").unwrap();
        let owner = std::fs::metadata(&folder).unwrap().uid();
        let check = |folder: &Path| in_place_problem(folder, program, owner).unwrap();
        assert_eq!(check(&folder), None, "a private folder is accepted");

        set(&folder.join(program), 0o666);
        assert_eq!(
            check(&folder),
            Some(std::fs::canonicalize(&folder).unwrap().join(program)),
            "a program others can write, by the path it resolves to"
        );
        set(&folder.join(program), 0o755);

        set(&folder, 0o770);
        assert!(check(&folder).is_some(), "a folder the group can write");
        set(&folder, 0o755);

        set(dir.path(), 0o777);
        assert!(
            check(&folder).is_some(),
            "a folder above that others can write"
        );
        set(dir.path(), 0o700);
        assert_eq!(check(&folder), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_under_a_sticky_shared_folder_is_accepted() {
        use std::os::unix::fs::MetadataExt;
        // /tmp is shared and sticky: another user cannot rename or remove an entry made by its owner.
        let dir = tempfile::Builder::new()
            .prefix("ampoule-in-place-")
            .tempdir_in("/tmp")
            .unwrap();
        let folder = dir.path().join("folder");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        std::fs::write(folder.join("bin/serve"), "").unwrap();
        let owner = std::fs::metadata(&folder).unwrap().uid();
        assert_eq!(
            in_place_problem(&folder, Path::new("bin/serve"), owner).unwrap(),
            None
        );
    }

    #[test]
    fn the_files_placeholder_is_replaced_in_every_argument() {
        let dir = tempfile_dir();
        let args = request(dir.path()).program_args(Path::new("/c/files"));
        assert_eq!(args, ["--model", "/c/files/model.gguf"]);
    }

    #[test]
    fn the_socket_placeholder_is_the_sockets_name() {
        let dir = tempfile_dir();
        let mut serving = request(dir.path());
        serving.socket = Some("server.sock".into());
        serving.args = vec!["--host".into(), "{socket}".into()];
        assert!(serving.validate().is_ok());
        assert_eq!(
            serving.program_args(Path::new("/c/files")),
            ["--host", "server.sock"]
        );
    }

    #[test]
    fn a_bad_socket_name_or_a_socket_placeholder_without_a_socket_is_refused() {
        let dir = tempfile_dir();
        let long = "s".repeat(MAX_SOCKET_NAME_BYTES + 1);
        for name in ["", ".", "..", "a/b", "a b", long.as_str()] {
            let mut bad = request(dir.path());
            bad.socket = Some(name.into());
            assert_eq!(
                problem(&bad),
                PolicyProblem::NativeSocketName(name.into()),
                "{name:?}"
            );
        }
        let mut longest = request(dir.path());
        longest.socket = Some("s".repeat(MAX_SOCKET_NAME_BYTES));
        assert!(longest.validate().is_ok());
        let mut unasked = request(dir.path());
        unasked.args.push("--host={socket}".into());
        assert_eq!(
            problem(&unasked),
            PolicyProblem::NativeSocketName("{socket}".into())
        );
    }

    #[test]
    fn a_socket_path_at_the_limit_is_allowed_and_one_byte_more_is_refused() {
        let at = PathBuf::from(format!("/{}", "a".repeat(MAX_SOCKET_PATH_BYTES - 1)));
        assert_eq!(at.as_os_str().len(), MAX_SOCKET_PATH_BYTES);
        assert!(check_socket_path(&at).is_ok());
        let over = PathBuf::from(format!("/{}", "a".repeat(MAX_SOCKET_PATH_BYTES)));
        match check_socket_path(&over) {
            Err(Error::SocketPathTooLong { path, limit }) => {
                assert_eq!(path, over);
                assert_eq!(limit, MAX_SOCKET_PATH_BYTES);
            }
            other => panic!("{other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_link_is_owner_only_replaces_a_stale_one_and_goes_when_dropped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile_dir();
        let links = dir.path().join("sockets");
        std::fs::create_dir_all(&links).unwrap();
        std::fs::write(links.join("run.sock"), "stale").unwrap();
        let link = SocketLink::make(&links, "run.sock", Path::new("/target/s.sock")).unwrap();
        assert_eq!(link.path(), links.join("run.sock"));
        assert_eq!(
            std::fs::read_link(link.path()).unwrap(),
            Path::new("/target/s.sock")
        );
        let mode = std::fs::metadata(&links).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let path = link.path().to_path_buf();
        drop(link);
        assert!(std::fs::symlink_metadata(path).is_err());
    }

    #[test]
    fn a_socket_link_too_long_is_refused_before_anything_is_made() {
        let dir = tempfile_dir();
        let links = dir.path().join("x".repeat(MAX_SOCKET_PATH_BYTES));
        match SocketLink::make(&links, "s", Path::new("/t")) {
            Err(error) => assert_eq!(error.code(), crate::ErrorCode::SocketPathTooLong),
            Ok(_) => panic!("made"),
        }
        assert!(!links.exists());
    }

    struct Withholds(bool);

    impl Confiner for Withholds {
        fn start(&self, _: &NativeRequest) -> Result<NativeRun, Error> {
            unreachable!()
        }
        fn can_withhold_gpu(&self) -> bool {
            self.0
        }
        fn can_withhold_socket(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn the_socket_grant_is_the_request_and_the_sandbox_says_whether_it_holds() {
        let dir = tempfile_dir();
        let mut asked = request(dir.path());
        for (socket, withholds) in [(false, false), (true, false), (false, true), (true, true)] {
            asked.socket = socket.then(|| "s.sock".to_string());
            assert_eq!(
                SocketGrant::of(&asked, &Withholds(withholds)),
                SocketGrant {
                    granted: socket,
                    enforced: withholds
                }
            );
        }
    }

    #[test]
    fn the_gpu_grant_is_the_request_and_the_sandbox_says_whether_it_holds() {
        let dir = tempfile_dir();
        let mut asked = request(dir.path());
        for (gpu, withholds) in [(false, false), (false, true), (true, false), (true, true)] {
            asked.gpu = gpu;
            assert_eq!(
                GpuGrant::of(&asked, &Withholds(withholds)),
                GpuGrant {
                    granted: gpu,
                    enforced: withholds
                }
            );
        }
    }

    /// A scratch folder, removed when dropped.
    fn tempfile_dir() -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "ampoule-native-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

//! Where ampoule keeps its files (ADR 0009). A project's copies and secrets are in its workspace,
//! in the folder workroom gives the product `ampoule`; the guest image is not per project, so it is
//! in the product's own folder. No environment variable names a location.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use workroom::Product;

/// A workspace, as workroom names it: its name, and its main directory.
pub use workroom::Workspace;
use workroom_fs::{FsDirectories, FsRegistry};

/// The name of this product in workroom: its folder in every workspace.
pub const PRODUCT: &str = "ampoule";

/// The folder, in a workspace's ampoule folder, where a run's copies are made.
pub const COPIES_FOLDER: &str = "copies";
/// The name of a workspace's policy file in ampoule's folder of it (ADR 0055).
pub const POLICY_FILE: &str = "policy.toml";

/// The folder, in a workspace's ampoule folder, where the disk images of a run's read-only grants are
/// written (ADR 0044).
pub const DISKS_FOLDER: &str = "disks";

/// The folder, in a workspace's ampoule folder, where the secrets are kept.
pub const SECRETS_FOLDER: &str = "secrets";

/// The hold a run keeps on its workspace, from workroom. It is released when dropped.
pub type Hold = <FsRegistry as workroom::Registry>::Hold;

/// Why a location could not be found or used.
#[derive(Debug)]
pub enum DataError {
    /// The directory is not inside any workspace.
    NoWorkspace {
        /// The directory.
        dir: PathBuf,
    },
    /// The home directory cannot be found.
    NoHome,
    /// workroom refused, or could not do what was asked.
    Workroom(workroom::Error),
    /// A secret's file cannot be read.
    Secret {
        /// The secret's name.
        name: String,
        /// The system's error.
        source: io::Error,
    },
    /// A secret's file can be read by others than its owner. It is refused, not used.
    SecretNotPrivate {
        /// The secret's name.
        name: String,
        /// The file.
        path: PathBuf,
    },
    /// A digest is not 64 lowercase hex digits, so it names no image folder.
    BadDigest(String),
    /// Another error of the file system.
    Io(io::Error),
}

impl DataError {
    /// The error's identity, as a caller matches it: `no_workspace`, `secret_unreadable`,
    /// `policy_invalid` (a digest that names no image) or `data`.
    pub fn code(&self) -> &'static str {
        match self {
            DataError::NoWorkspace { .. } => "no_workspace",
            DataError::Secret { .. } | DataError::SecretNotPrivate { .. } => "secret_unreadable",
            DataError::BadDigest(_) => "policy_invalid",
            DataError::NoHome | DataError::Workroom(_) | DataError::Io(_) => "data",
        }
    }
}

impl std::fmt::Display for DataError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DataError::NoWorkspace { dir } => {
                write!(f, "{} is not inside a workspace", dir.display())
            }
            DataError::NoHome => write!(f, "the home directory cannot be found"),
            DataError::Workroom(error) => write!(f, "{error}"),
            DataError::Secret { name, source } => {
                write!(f, "secret {name} cannot be read ({source})")
            }
            DataError::SecretNotPrivate { name, path } => write!(
                f,
                "secret {name} is readable by others than its owner: {}",
                path.display()
            ),
            DataError::BadDigest(digest) => write!(f, "{digest} is not an image digest"),
            DataError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for DataError {}

/// The locations of one user's machine: the home directory, and the workspaces in it.
pub struct Locations {
    home: PathBuf,
    rooms: workroom::Workroom<FsRegistry, FsDirectories>,
}

impl Locations {
    /// The locations of the user running the program.
    pub fn here() -> Result<Locations, DataError> {
        let place = workroom_fs::here().map_err(DataError::Workroom)?;
        Ok(Locations::at(place.real_home.clone(), place.home))
    }

    /// The locations of the home directory `home` (its real path), with the workspaces in
    /// `<home>/.chrysopoet`. Tests use it with a folder of their own.
    pub fn at(real_home: PathBuf, home: PathBuf) -> Locations {
        let rooms = workroom::Workroom::new(
            FsRegistry::for_home(&home),
            FsDirectories,
            real_home.clone(),
        );
        Locations {
            home: real_home,
            rooms,
        }
    }

    /// The real path of the home directory these locations are in.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The workspace of `dir`: the one whose main directory is `dir`, or the nearest above it.
    /// [`DataError::NoWorkspace`] when there is none. A workspace is not created here: see
    /// [`Locations::locate_or_create_workspace`] and [`Locations::create_workspace_asking`].
    pub fn workspace_of(&self, dir: &Path) -> Result<Workspace, DataError> {
        self.rooms.locate(dir).map_err(|error| match error {
            workroom::Error::NoWorkspace => DataError::NoWorkspace {
                dir: dir.to_path_buf(),
            },
            other => DataError::Workroom(other),
        })
    }

    /// The workspace of `dir`, or, when it has none, the one workroom proposes, created
    /// (workroom ADR 0003). The flag says whether this call created it.
    pub fn locate_or_create_workspace(&self, dir: &Path) -> Result<(Workspace, bool), DataError> {
        let located = self
            .rooms
            .locate_or_create(dir)
            .map_err(DataError::Workroom)?;
        Ok((located.details.workspace, located.created))
    }

    /// Creates a workspace for `dir` with workroom's questions, asked through `input` and `out`: the
    /// main directory when the repository root is not `dir`, and the name, each with workroom's
    /// proposal as its default (workroom ADR 0003). The caller asks only when there is a terminal.
    pub fn create_workspace_asking(
        &self,
        dir: &Path,
        input: &mut impl io::BufRead,
        out: &mut impl io::Write,
    ) -> Result<Workspace, DataError> {
        let choice = workroom_prompt::ask_new_workspace(&self.rooms, dir, None, None, input, out)
            .map_err(|error| match error {
            workroom_prompt::AskError::Io(error) => DataError::Io(error),
            workroom_prompt::AskError::Workroom(error) => DataError::Workroom(error),
        })?;
        let details = self
            .rooms
            .create(&choice.name, &choice.dir, false)
            .map_err(DataError::Workroom)?;
        Ok(details.workspace)
    }

    fn product() -> Product {
        Product::parse(PRODUCT).expect("the product name is valid")
    }

    /// Holds the workspace for this product while the hold lives: `rename` and `delete` of the
    /// workspace are refused meanwhile.
    pub fn hold(&self, workspace: &Workspace) -> Result<Hold, DataError> {
        self.rooms
            .hold(&workspace.name, &Self::product())
            .map_err(DataError::Workroom)
    }

    /// The folder of this product in the workspace, made for its owner only when first asked for.
    pub fn product_dir(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        self.rooms
            .data_dir(&workspace.name, &Self::product())
            .map_err(DataError::Workroom)
    }

    /// The workspace's policy (ADR 0055): `policy.toml` in ampoule's folder of the workspace. Its
    /// lock is beside it, `policy.lock`. The file may not exist.
    pub fn policy_file(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        Ok(self.product_dir(workspace)?.join(POLICY_FILE))
    }

    /// The folder a run's copies are made in: made when first asked for.
    pub fn copies_dir(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        let dir = self.product_dir(workspace)?.join(COPIES_FOLDER);
        fs::create_dir_all(&dir).map_err(DataError::Io)?;
        Ok(dir)
    }

    /// The folder the disk images of a run's read-only grants are written in (ADR 0044): made, for its
    /// owner only, when first asked for. A run removes its images as it ends.
    pub fn disks_dir(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        let dir = self.product_dir(workspace)?.join(DISKS_FOLDER);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .map_err(DataError::Io)?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(&dir).map_err(DataError::Io)?;
        Ok(dir)
    }

    /// The file that holds the value of a secret, in the workspace. Its name is the secret's.
    pub fn secret_file(&self, workspace: &Workspace, name: &str) -> Result<PathBuf, DataError> {
        Ok(self.product_dir(workspace)?.join(SECRETS_FOLDER).join(name))
    }

    /// The value of a secret: its file's content, or `None` when there is no file. A file that others
    /// can read is refused, and never used. The value is not logged or shown by this function.
    pub fn read_secret(
        &self,
        workspace: &Workspace,
        name: &str,
    ) -> Result<Option<Vec<u8>>, DataError> {
        let path = self.secret_file(workspace, name)?;
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(DataError::Secret {
                    name: name.to_string(),
                    source,
                })
            }
        };
        if !private(&meta) {
            return Err(DataError::SecretNotPrivate {
                name: name.to_string(),
                path,
            });
        }
        let mut value = fs::read(&path).map_err(|source| DataError::Secret {
            name: name.to_string(),
            source,
        })?;
        // A file written by an editor ends with a newline that is not part of the secret.
        while value.last() == Some(&b'\n') {
            value.pop();
        }
        Ok(Some(value))
    }

    /// The folder of the guest image with this digest, as the image's build makes it:
    /// `<home>/.chrysopoet/ampoule/images/<digest>/rootfs`. It is not per project, so no workspace is
    /// named. The folder may not exist.
    pub fn image_dir(&self, digest: &str) -> Result<PathBuf, DataError> {
        let valid = digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !valid {
            return Err(DataError::BadDigest(digest.to_string()));
        }
        Ok(workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("images")
            .join(digest)
            .join("rootfs"))
    }
}

impl Locations {
    /// The store of toolchain packs: `<home>/.chrysopoet/ampoule/toolchains` (ADR 0030). It is not
    /// per project: a pack is shared by every workspace.
    pub fn toolchains_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("toolchains")
    }

    /// The store of kept copies (ADR 0053): `<home>/.chrysopoet/ampoule/kept`. A kept copy is not a
    /// workspace's own: forks of it may serve several agents, so it is not under a workspace.
    pub fn kept_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("kept")
    }
}

impl Locations {
    /// The folder of the native sandbox's helpers on macOS: `<home>/.chrysopoet/ampoule/cells`
    /// (ADR 0017). It is not per project.
    pub fn cells_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("cells")
    }
}

impl Locations {
    /// The folder of the native runs on Linux: `<home>/.chrysopoet/ampoule/native-runs` (ADR 0018).
    /// Each run has a folder in it, removed when the program stops.
    pub fn native_runs_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("native-runs")
    }

    /// The folder of the links a caller connects to for native programs' sockets:
    /// `<home>/.chrysopoet/ampoule/sockets` (ADR 0046). Owner-only; each link goes when its program
    /// stops.
    pub fn sockets_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("sockets")
    }
}

impl Locations {
    /// The user's receipt key: `<home>/.chrysopoet/ampoule/keys/receipt.key` (ADR 0019). It is not
    /// per project.
    pub fn receipt_key_file(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("keys")
            .join("receipt.key")
    }
}

/// The Landlock helper `ampoule-confine` installed beside the `ampoule` binary `exe` (ADR 0018). It
/// is never looked for on the `PATH`.
pub fn confine_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-confine")
}

/// The App Sandbox helper `ampoule-cell` installed beside the `ampoule` binary `exe` (ADR 0017). It
/// is never looked for on the `PATH`.
pub fn cell_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-cell")
}

/// The runner that starts a microVM: the program `ampoule-krun-runner` that is installed beside the
/// `ampoule` binary `exe`. It is never looked for on the `PATH`.
pub fn runner_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-krun-runner")
}

#[cfg(unix)]
fn private(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn private(_meta: &fs::Metadata) -> bool {
    // Windows has no owner-only mode in the standard library; the folder is private to its owner
    // (workroom), and that is what this checks on such a system.
    true
}

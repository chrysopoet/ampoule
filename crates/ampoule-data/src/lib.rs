//! Where ampoule keeps its files. A project's copies are in its workspace,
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
/// The name of a workspace's policy file in ampoule's folder of it.
pub const POLICY_FILE: &str = "policy.toml";

/// The folder, in a workspace's ampoule folder, where the disk images of a run's read-only grants are
/// written.
pub const DISKS_FOLDER: &str = "disks";

/// The file, in ampoule's folder of a workspace and in ampoule's own folder, that holds the
/// folder's id in the secret store: the accounts of its items begin with it.
pub const STORE_ID_FILE: &str = "store-id";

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
    /// A folder's id in the secret store is not one ampoule wrote. It is refused, so no
    /// item of another folder is read in its place.
    BadStoreId(PathBuf),
    /// A digest is not 64 lowercase hex digits, so it names no image folder.
    BadDigest(String),
    /// Another error of the file system.
    Io(io::Error),
}

impl DataError {
    /// The error's identity, as a caller matches it: `no_workspace`, `policy_invalid` (a digest
    /// that names no image) or `data`.
    pub fn code(&self) -> &'static str {
        match self {
            DataError::NoWorkspace { .. } => "no_workspace",
            DataError::BadDigest(_) => "policy_invalid",
            DataError::NoHome
            | DataError::Workroom(_)
            | DataError::BadStoreId(_)
            | DataError::Io(_) => "data",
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
            DataError::BadStoreId(path) => {
                write!(f, "{} does not hold an id ampoule wrote", path.display())
            }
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

    /// Deletes `workspace` and the data of every product in it, through workroom. Its main
    /// directory is never touched. A held workspace is refused. For a caller that made a workspace
    /// only for one run, such as an install, and leaves none behind.
    pub fn delete_workspace(&self, workspace: &Workspace) -> Result<(), DataError> {
        self.rooms
            .delete(workspace.name.as_str())
            .map(|_| ())
            .map_err(DataError::Workroom)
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

    /// The workspace's policy: `policy.toml` in ampoule's folder of the workspace. Its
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

    /// The folder the disk images of a run's read-only grants are written in: made, for its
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

    /// The account of the secret `name` of the workspace in the secret store:
    /// `<id>/secret/<name>`, where the id is that of ampoule's folder of the workspace, made the
    /// first time it is asked for. The id moves with the folder, so a renamed workspace keeps its
    /// secrets, and a new workspace of an old name has none of the old one's.
    pub fn secret_account(&self, workspace: &Workspace, name: &str) -> Result<String, DataError> {
        Ok(format!(
            "{}/secret/{name}",
            store_id(&self.product_dir(workspace)?)?
        ))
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
    /// The store of toolchain packs: `<home>/.chrysopoet/ampoule/toolchains`. It is not
    /// per project: a pack is shared by every workspace.
    pub fn toolchains_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("toolchains")
    }

    /// The store of kept copies: `<home>/.chrysopoet/ampoule/kept`. A kept copy is not a
    /// workspace's own: it outlives the sandbox session that made it.
    pub fn kept_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("kept")
    }
}

impl Locations {
    /// The folder of the native sandbox's helpers on macOS: `<home>/.chrysopoet/ampoule/cells`
    ///. It is not per project.
    pub fn cells_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("cells")
    }
}

impl Locations {
    /// The folder of the native runs on Linux: `<home>/.chrysopoet/ampoule/native-runs`.
    /// Each run has a folder in it, removed when the program stops.
    pub fn native_runs_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("native-runs")
    }

    /// The folder of the links a caller connects to for native programs' sockets:
    /// `<home>/.chrysopoet/ampoule/sockets`. Owner-only; each link goes when its program
    /// stops.
    pub fn sockets_dir(&self) -> PathBuf {
        workroom_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("sockets")
    }
}

impl Locations {
    /// The account of the user's receipt key in the secret store:
    /// `<id>/receipt-key`, where the id is that of ampoule's own folder,
    /// `<home>/.chrysopoet/ampoule`, made the first time it is asked for. It is not per project.
    pub fn receipt_key_account(&self) -> Result<String, DataError> {
        let folder = workroom_fs::products_root(&self.home).join(PRODUCT);
        create_private_dir(&folder)?;
        Ok(format!("{}/receipt-key", store_id(&folder)?))
    }
}

/// The Landlock helper `ampoule-confine` installed beside the `ampoule` binary `exe`. It
/// is never looked for on the `PATH`.
pub fn confine_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-confine")
}

/// The App Sandbox helper `ampoule-cell` installed beside the `ampoule` binary `exe`. It
/// is never looked for on the `PATH`.
pub fn cell_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-cell")
}

/// The runner that starts a microVM: the program `ampoule-krun-runner` that is installed beside the
/// `ampoule` binary `exe`. It is never looked for on the `PATH`.
pub fn runner_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-krun-runner")
}

/// The runner of the belljar tier: the program `ampoule-belljar-runner` that is installed beside
/// the `ampoule` binary `exe` (ADR kk9u). It is never looked for on the `PATH`.
pub fn belljar_runner_beside(exe: &Path) -> PathBuf {
    exe.with_file_name("ampoule-belljar-runner")
}

/// The length of a folder's id in the secret store, in hex digits: 128 bits.
const STORE_ID_DIGITS: usize = 32;

/// The id of `folder` in the secret store: the content of its `store-id` file, made from the
/// system's random source the first time. It is written beside its place and linked in, which
/// fails when another process made it meanwhile, so two processes always agree on one id.
fn store_id(folder: &Path) -> Result<String, DataError> {
    let path = folder.join(STORE_ID_FILE);
    match fs::read_to_string(&path) {
        Ok(id) => return checked_store_id(id, &path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(DataError::Io(error)),
    }
    let id = random_id();
    let beside = folder.join(format!("{STORE_ID_FILE}.{id}.tmp"));
    fs::write(&beside, &id).map_err(DataError::Io)?;
    let linked = fs::hard_link(&beside, &path);
    let _ = fs::remove_file(&beside);
    match linked {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(DataError::Io(error)),
    }
    checked_store_id(fs::read_to_string(&path).map_err(DataError::Io)?, &path)
}

/// The id as ampoule writes it: 32 lowercase hex digits, and nothing else.
fn checked_store_id(id: String, path: &Path) -> Result<String, DataError> {
    let valid = id.len() == STORE_ID_DIGITS
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid {
        return Err(DataError::BadStoreId(path.to_path_buf()));
    }
    Ok(id)
}

/// 128 bits from the system's random source, in hex. The id is a name, not a secret: the standard
/// library's hasher keys, which it takes from the system's random source, are enough.
fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

/// Makes `dir` for its owner only, when it is not there.
fn create_private_dir(dir: &Path) -> Result<(), DataError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(DataError::Io)
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir).map_err(DataError::Io)
}

//! Where poet-sandbox keeps its files. A project's copies are in its workspace,
//! in the folder poet-workspace gives the product `poet-sandbox`; what is not per project, such as the
//! toolchain packs, is in the product's own folder. No environment variable names a location.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use poet_workspace::Product;

/// A workspace, as poet-workspace names it: its name, and its main directory.
pub use poet_workspace::Workspace;
use poet_workspace_fs::{FsDirectories, FsRegistry};

/// The name of this product in poet-workspace: its folder in every workspace.
pub const PRODUCT: &str = "poet-sandbox";

/// The folder, in a workspace's poet-sandbox folder, where a run's copies are made.
pub const COPIES_FOLDER: &str = "copies";
/// The folder, in a workspace's poet-sandbox folder, where its seeds are kept.
pub const SEEDS_FOLDER: &str = "seeds";
/// The name of a workspace's policy file in poet-sandbox's folder of it.
pub const POLICY_FILE: &str = "policy.toml";

/// The file, in poet-sandbox's folder of a workspace and in poet-sandbox's own folder, that holds the
/// folder's id in the secret store: the accounts of its items begin with it.
pub const STORE_ID_FILE: &str = "store-id";

/// The hold a run keeps on its workspace, from poet-workspace. It is released when dropped.
pub type Hold = <FsRegistry as poet_workspace::Registry>::Hold;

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
    /// poet-workspace refused, or could not do what was asked.
    Workspace(poet_workspace::Error),
    /// A folder's id in the secret store is not one poet-sandbox wrote. It is refused, so no
    /// item of another folder is read in its place.
    BadStoreId(PathBuf),
    /// Another error of the file system.
    Io(io::Error),
}

impl DataError {
    /// The error's identity, as a caller matches it: `no_workspace` or `data`.
    pub fn code(&self) -> &'static str {
        match self {
            DataError::NoWorkspace { .. } => "no_workspace",
            DataError::NoHome
            | DataError::Workspace(_)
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
            DataError::Workspace(error) => write!(f, "{error}"),
            DataError::BadStoreId(path) => {
                write!(
                    f,
                    "{} does not hold an id poet-sandbox wrote",
                    path.display()
                )
            }
            DataError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for DataError {}

/// The locations of one user's machine: the home directory, and the workspaces in it.
pub struct Locations {
    home: PathBuf,
    workspaces: poet_workspace::Workspaces<FsRegistry, FsDirectories>,
}

impl Locations {
    /// The locations of the user running the program.
    pub fn here() -> Result<Locations, DataError> {
        let place = poet_workspace_fs::here().map_err(DataError::Workspace)?;
        Ok(Locations::at(place.real_home.clone(), place.home))
    }

    /// The locations of the home directory `home` (its real path), with the workspaces in
    /// `<home>/.chrysopoet`. Tests use it with a folder of their own.
    pub fn at(real_home: PathBuf, home: PathBuf) -> Locations {
        let workspaces = poet_workspace::Workspaces::new(
            FsRegistry::for_home(&home),
            FsDirectories,
            real_home.clone(),
        );
        Locations {
            home: real_home,
            workspaces,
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
        self.workspaces.locate(dir).map_err(|error| match error {
            poet_workspace::Error::NoWorkspace => DataError::NoWorkspace {
                dir: dir.to_path_buf(),
            },
            other => DataError::Workspace(other),
        })
    }

    /// The workspace of `dir`, or, when it has none, the one poet-workspace proposes, created
    /// (poet-workspace ADR 0003). The flag says whether this call created it.
    pub fn locate_or_create_workspace(&self, dir: &Path) -> Result<(Workspace, bool), DataError> {
        let located = self
            .workspaces
            .locate_or_create(dir)
            .map_err(DataError::Workspace)?;
        Ok((located.details.workspace, located.created))
    }

    /// Creates a workspace for `dir` with poet-workspace's questions, asked through `input` and `out`: the
    /// main directory when the repository root is not `dir`, and the name, each with poet-workspace's
    /// proposal as its default (poet-workspace ADR 0003). The caller asks only when there is a terminal.
    pub fn create_workspace_asking(
        &self,
        dir: &Path,
        input: &mut impl io::BufRead,
        out: &mut impl io::Write,
    ) -> Result<Workspace, DataError> {
        let choice =
            poet_workspace_prompt::ask_new_workspace(&self.workspaces, dir, None, None, input, out)
                .map_err(|error| match error {
                    poet_workspace_prompt::AskError::Io(error) => DataError::Io(error),
                    poet_workspace_prompt::AskError::Workspace(error) => {
                        DataError::Workspace(error)
                    }
                })?;
        let details = self
            .workspaces
            .create(&choice.name, &choice.dir, false)
            .map_err(DataError::Workspace)?;
        Ok(details.workspace)
    }

    /// Deletes `workspace` and the data of every product in it, through poet-workspace. Its main
    /// directory is never touched. A held workspace is refused. For a caller that made a workspace
    /// only for one run, such as an install, and leaves none behind.
    pub fn delete_workspace(&self, workspace: &Workspace) -> Result<(), DataError> {
        self.workspaces
            .delete(workspace.name.as_str())
            .map(|_| ())
            .map_err(DataError::Workspace)
    }

    fn product() -> Product {
        Product::parse(PRODUCT).expect("the product name is valid")
    }

    /// Holds the workspace for this product while the hold lives: `rename` and `delete` of the
    /// workspace are refused meanwhile.
    pub fn hold(&self, workspace: &Workspace) -> Result<Hold, DataError> {
        self.workspaces
            .hold(&workspace.name, &Self::product())
            .map_err(DataError::Workspace)
    }

    /// The folder of this product in the workspace, made for its owner only when first asked for.
    pub fn product_dir(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        self.workspaces
            .data_dir(&workspace.name, &Self::product())
            .map_err(DataError::Workspace)
    }

    /// Resolve a policy without creating the product folder.
    pub fn policy_location(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        let details = self
            .workspaces
            .show(workspace.name.as_str())
            .map_err(DataError::Workspace)?;
        Ok(details.folder.join(PRODUCT).join(POLICY_FILE))
    }

    /// The workspace's policy: `policy.toml` in poet-sandbox's folder of the workspace. Its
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

    /// The store of the workspace's seeds: `seeds` in poet-sandbox's folder of the workspace, made for
    /// its owner only when first asked for. Each seed is an image named by its SHA-256.
    pub fn seeds_dir(&self, workspace: &Workspace) -> Result<PathBuf, DataError> {
        let dir = self.product_dir(workspace)?.join(SEEDS_FOLDER);
        create_private_dir(&dir)?;
        Ok(dir)
    }

    /// The account of the secret `name` of the workspace in the secret store:
    /// `<id>/secret/<name>`, where the id is that of poet-sandbox's folder of the workspace, made the
    /// first time it is asked for. The id moves with the folder, so a renamed workspace keeps its
    /// secrets, and a new workspace of an old name has none of the old one's.
    pub fn secret_account(&self, workspace: &Workspace, name: &str) -> Result<String, DataError> {
        Ok(format!(
            "{}/secret/{name}",
            store_id(&self.product_dir(workspace)?)?
        ))
    }
}

impl Locations {
    /// The store of toolchain packs: `<home>/.chrysopoet/poet-sandbox/toolchains`. It is not
    /// per project: a pack is shared by every workspace.
    pub fn toolchains_dir(&self) -> PathBuf {
        poet_workspace_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("toolchains")
    }

    /// The store of kept copies: `<home>/.chrysopoet/poet-sandbox/kept`. A kept copy is not a
    /// workspace's own: it outlives the sandbox session that made it.
    pub fn kept_dir(&self) -> PathBuf {
        poet_workspace_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("kept")
    }
}

impl Locations {
    /// The folder of the native sandbox's helpers on macOS: `<home>/.chrysopoet/poet-sandbox/cells`
    ///. It is not per project.
    pub fn cells_dir(&self) -> PathBuf {
        poet_workspace_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("cells")
    }
}

impl Locations {
    /// The folder of the native runs on Linux: `<home>/.chrysopoet/poet-sandbox/native-runs`.
    /// Each run has a folder in it, removed when the program stops.
    pub fn native_runs_dir(&self) -> PathBuf {
        poet_workspace_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("native-runs")
    }

    /// The folder of the links a caller connects to for native programs' sockets:
    /// `<home>/.chrysopoet/poet-sandbox/sockets`. Owner-only; each link goes when its program
    /// stops.
    pub fn sockets_dir(&self) -> PathBuf {
        poet_workspace_fs::products_root(&self.home)
            .join(PRODUCT)
            .join("sockets")
    }
}

impl Locations {
    /// The account of the user's receipt key in the secret store:
    /// `<id>/receipt-key-rfc10073`, where the id is that of poet-sandbox's own folder,
    /// `<home>/.chrysopoet/poet-sandbox`, made the first time it is asked for. It is not per project.
    pub fn receipt_key_account(&self) -> Result<String, DataError> {
        let folder = poet_workspace_fs::products_root(&self.home).join(PRODUCT);
        create_private_dir(&folder)?;
        Ok(format!("{}/receipt-key-rfc10073", store_id(&folder)?))
    }
}

/// The Landlock helper `poet-sandbox-confine` installed beside the `poet-sandbox` binary `exe` (or in a
/// sibling `../libexec` folder, following symlinks). It is never looked for on the `PATH`.
pub fn confine_beside(exe: &Path) -> PathBuf {
    helper_beside(exe, "poet-sandbox-confine")
}

/// The App Sandbox helper `poet-sandbox-cell` installed beside the `poet-sandbox` binary `exe` (or in a
/// sibling `../libexec` folder, following symlinks). It is never looked for on the `PATH`.
pub fn cell_beside(exe: &Path) -> PathBuf {
    helper_beside(exe, "poet-sandbox-cell")
}

/// The runner of the VM sandbox: the program `poet-sandbox-vm-runner` that is installed beside
/// the `poet-sandbox` binary `exe` (or in a sibling `../libexec` folder, following symlinks; ADR nbn5).
/// It is never looked for on the `PATH`.
pub fn vm_runner_beside(exe: &Path) -> PathBuf {
    helper_beside(exe, "poet-sandbox-vm-runner")
}

/// Resolves an internal helper binary next to `exe` or in a sibling `../libexec` directory,
/// following symlinks (such as Homebrew's `/opt/homebrew/bin/poet-sandbox -> ../Cellar/.../bin/poet-sandbox`).
/// Falls back to `exe.with_file_name(name)` when none of those locations exist yet.
fn helper_beside(exe: &Path, name: &str) -> PathBuf {
    let direct = exe.with_file_name(name);
    if direct.is_file() {
        return direct;
    }
    if let Some(found) = libexec_sibling(exe, name) {
        return found;
    }
    if let Ok(real) = fs::canonicalize(exe) {
        let real_direct = real.with_file_name(name);
        if real_direct.is_file() {
            return real_direct;
        }
        if let Some(found) = libexec_sibling(&real, name) {
            return found;
        }
    }
    direct
}

fn libexec_sibling(exe: &Path, name: &str) -> Option<PathBuf> {
    let candidate = exe.parent()?.parent()?.join("libexec").join(name);
    candidate.is_file().then_some(candidate)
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

/// The id as poet-sandbox writes it: 32 lowercase hex digits, and nothing else.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "poet-sandbox-data-test-{tag}-{}-{}",
            std::process::id(),
            random_id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn helper_lookup_supports_flat_libexec_and_symlinked_homebrew_layouts() {
        let root = temp_dir("helper-lookup");

        // 1. Flat sibling layout (e.g. target/debug or ~/.local/bin).
        let flat = root.join("flat");
        fs::create_dir_all(&flat).unwrap();
        let flat_exe = flat.join("poet-sandbox");
        let flat_runner = flat.join("poet-sandbox-vm-runner");
        fs::write(&flat_exe, b"").unwrap();
        fs::write(&flat_runner, b"").unwrap();
        assert_eq!(vm_runner_beside(&flat_exe), flat_runner);

        // 2. Prefix bin/ + libexec/ layout (extracted release tarball).
        let prefix = root.join("prefix");
        fs::create_dir_all(prefix.join("bin")).unwrap();
        fs::create_dir_all(prefix.join("libexec")).unwrap();
        let prefix_exe = prefix.join("bin/poet-sandbox");
        let prefix_runner = prefix.join("libexec/poet-sandbox-vm-runner");
        let prefix_cell = prefix.join("libexec/poet-sandbox-cell");
        fs::write(&prefix_exe, b"").unwrap();
        fs::write(&prefix_runner, b"").unwrap();
        fs::write(&prefix_cell, b"").unwrap();
        assert_eq!(vm_runner_beside(&prefix_exe), prefix_runner);
        assert_eq!(cell_beside(&prefix_exe), prefix_cell);

        // 3. Symlinked Homebrew layout (/opt/homebrew/bin/poet-sandbox -> ../Cellar/.../bin/poet-sandbox).
        #[cfg(unix)]
        {
            let linked_bin = root.join("homebrew/bin");
            fs::create_dir_all(&linked_bin).unwrap();
            let symlink_exe = linked_bin.join("poet-sandbox");
            std::os::unix::fs::symlink(&prefix_exe, &symlink_exe).unwrap();
            assert_eq!(
                vm_runner_beside(&symlink_exe),
                fs::canonicalize(&prefix_runner).unwrap()
            );
            assert_eq!(
                cell_beside(&symlink_exe),
                fs::canonicalize(&prefix_cell).unwrap()
            );

            // Symlinked flat install (/usr/local/bin/poet-sandbox -> /opt/flat/poet-sandbox).
            let flat_link = root.join("usr-local-bin/poet-sandbox");
            fs::create_dir_all(flat_link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&flat_exe, &flat_link).unwrap();
            assert_eq!(
                vm_runner_beside(&flat_link),
                fs::canonicalize(&flat_runner).unwrap()
            );
        }

        // 4. Missing helper falls back to direct sibling path.
        let empty_exe = root.join("empty/poet-sandbox");
        assert_eq!(
            vm_runner_beside(&empty_exe),
            root.join("empty/poet-sandbox-vm-runner")
        );

        let _ = fs::remove_dir_all(&root);
    }
}

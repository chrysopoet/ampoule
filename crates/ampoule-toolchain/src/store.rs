//! The store of packs (ADR 0033): `<store>/<tree digest>/pack`, fetched the first time a policy
//! names it, and checked by its stamped digest every time after.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ampoule_sandbox::Images;
use sha2::{Digest, Sha256};

use crate::unpack::unpack;
use crate::{Download, Pack, ToolchainError};

/// The packs on this machine, under one folder (`~/.chrysopoet/ampoule/toolchains`, which
/// `ampoule-data` gives).
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// Checks of packs that run while the caller goes on: [`PackCheck::wait`] gives the first failure.
#[derive(Debug)]
pub struct PackCheck {
    handles: Vec<std::thread::JoinHandle<Result<(), ToolchainError>>>,
}

impl PackCheck {
    /// Waits for every check, and returns the first that failed.
    pub fn wait(self) -> Result<(), ToolchainError> {
        let mut first = Ok(());
        for handle in self.handles {
            let result = handle.join().unwrap_or_else(|_| {
                Err(ToolchainError::StoreFailed(io::Error::other(
                    "a check of a pack stopped",
                )))
            });
            if first.is_ok() {
                first = result;
            }
        }
        first
    }
}

/// What a caller is told while a pack is fetched, for its user.
pub type Progress<'a> = &'a dyn Fn(&str);

fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Writes the pack's scripts into its tree, executable, naming the folder it is mounted at.
fn write_scripts(pack: &Pack, tree: &Path) -> Result<(), ToolchainError> {
    let guest = format!("/toolchains/{}", pack.tool);
    for script in &pack.scripts {
        let text = crate::scripts::script(&script.name, &guest).ok_or_else(|| {
            ToolchainError::Invalid {
                detail: format!("no script {}", script.name),
            }
        })?;
        let path = tree.join(&script.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(ToolchainError::StoreFailed)?;
        }
        fs::write(&path, text).map_err(ToolchainError::StoreFailed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(ToolchainError::StoreFailed)?;
        }
    }
    Ok(())
}

impl Store {
    /// The store under `root`, made when first written.
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    /// The folder `pack` has, or will have, in the store.
    pub fn folder(&self, pack: &Pack) -> PathBuf {
        self.root.join(&pack.tree).join("pack")
    }

    /// The folder of `pack`, ready to mount: fetched, unpacked and checked the first time; checked
    /// by `images` (the stamped digest) every time after. A pack that is there and is not its tree
    /// is [`ToolchainError::Mismatch`]: it is not used, and not removed, so its change can be
    /// looked at.
    pub fn ensure(
        &self,
        pack: &Pack,
        download: &dyn Download,
        images: &dyn Images,
        progress: Progress<'_>,
    ) -> Result<PathBuf, ToolchainError> {
        let folder = self.fetch_missing(pack, download, progress)?;
        self.check(pack, images)?;
        Ok(folder)
    }

    /// The folder of `pack`, fetched and checked against the catalog if this machine does not have
    /// it yet. A pack that is already there is not checked here: call [`Store::check`] (or
    /// [`Store::check_in_background`]) before any command uses it.
    pub fn fetch_missing(
        &self,
        pack: &Pack,
        download: &dyn Download,
        progress: Progress<'_>,
    ) -> Result<PathBuf, ToolchainError> {
        let folder = self.folder(pack);
        if !folder.is_dir() {
            self.fetch(pack, download, progress)?;
        }
        Ok(folder)
    }

    /// Checks the pack that is there against its tree, by `images` (the stamped digest). A pack that
    /// is not its tree is [`ToolchainError::Mismatch`].
    pub fn check(&self, pack: &Pack, images: &dyn Images) -> Result<(), ToolchainError> {
        let folder = self.folder(pack);
        let found = images
            .digest(&folder)
            .map_err(|error| ToolchainError::StoreFailed(io::Error::other(error.to_string())))?;
        if found != pack.tree {
            return Err(ToolchainError::Mismatch {
                what: folder.display().to_string(),
                expected: pack.tree.clone(),
                found,
            });
        }
        Ok(())
    }

    /// Checks `packs` on threads of their own, while the caller goes on (such as booting a guest),
    /// and returns the check to wait for before any command uses them (ADR 0033).
    pub fn check_in_background<I>(&self, packs: &[Pack], images: I) -> PackCheck
    where
        I: Images + Clone + Send + 'static,
    {
        let handles = packs
            .iter()
            .map(|pack| {
                let (store, pack, images) = (self.clone(), pack.clone(), images.clone());
                std::thread::spawn(move || store.check(&pack, &images))
            })
            .collect();
        PackCheck { handles }
    }

    /// Fetches, checks and unpacks every part into a folder of its own, checks the tree, and moves
    /// it into place in one rename. On any failure nothing is kept.
    fn fetch(
        &self,
        pack: &Pack,
        download: &dyn Download,
        progress: Progress<'_>,
    ) -> Result<(), ToolchainError> {
        let store = ToolchainError::StoreFailed;
        fs::create_dir_all(&self.root).map_err(store)?;
        let work = tempfile::Builder::new()
            .prefix(".fetch-")
            .tempdir_in(&self.root)
            .map_err(store)?;
        let tree = work.path().join("tree");
        fs::create_dir_all(&tree).map_err(store)?;
        for (index, part) in pack.parts.iter().enumerate() {
            progress(&format!(
                "fetching {}@{} for the guest, part {} of {}: {}",
                pack.tool,
                pack.version,
                index + 1,
                pack.parts.len(),
                part.url
            ));
            let file = work.path().join(format!("part-{index}"));
            download
                .fetch(&part.url, &file)
                .map_err(|source| ToolchainError::FetchFailed {
                    url: part.url.clone(),
                    source,
                })?;
            let found = sha256_of(&file).map_err(store)?;
            if found != part.sha256 {
                return Err(ToolchainError::Mismatch {
                    what: part.url.clone(),
                    expected: part.sha256.clone(),
                    found,
                });
            }
            unpack(&file, part.layout, &tree)?;
            fs::remove_file(&file).map_err(store)?;
        }
        write_scripts(pack, &tree)?;
        let found = ampoule_image::tree_digest(&tree).map_err(store)?;
        if found != pack.tree {
            return Err(ToolchainError::Mismatch {
                what: format!("the tree of {}@{}", pack.tool, pack.version),
                expected: pack.tree.clone(),
                found,
            });
        }
        let dest = self.folder(pack);
        fs::create_dir_all(dest.parent().expect("a pack folder has a parent")).map_err(store)?;
        match fs::rename(&tree, &dest) {
            Ok(()) => Ok(()),
            // Another run put it there first: it is checked like any pack that is there.
            Err(_) if dest.is_dir() => Ok(()),
            Err(error) => Err(store(error)),
        }
    }

    /// Assembles `pack` from its parts into `into`, which must not exist, without checking the tree:
    /// what the catalog's maintainer runs to learn a new pack's digest.
    pub fn assemble(
        pack: &Pack,
        download: &dyn Download,
        into: &Path,
        progress: Progress<'_>,
    ) -> Result<String, ToolchainError> {
        let store = ToolchainError::StoreFailed;
        let parent = into.parent().unwrap_or(Path::new("."));
        let work = tempfile::Builder::new()
            .prefix(".assemble-")
            .tempdir_in(parent)
            .map_err(store)?;
        fs::create_dir(into).map_err(store)?;
        for (index, part) in pack.parts.iter().enumerate() {
            progress(&format!("fetching {}", part.url));
            let file = work.path().join(format!("part-{index}"));
            download
                .fetch(&part.url, &file)
                .map_err(|source| ToolchainError::FetchFailed {
                    url: part.url.clone(),
                    source,
                })?;
            let found = sha256_of(&file).map_err(store)?;
            if found != part.sha256 {
                return Err(ToolchainError::Mismatch {
                    what: part.url.clone(),
                    expected: part.sha256.clone(),
                    found,
                });
            }
            unpack(&file, part.layout, into)?;
        }
        write_scripts(pack, into)?;
        ampoule_image::tree_digest(into).map_err(store)
    }
}

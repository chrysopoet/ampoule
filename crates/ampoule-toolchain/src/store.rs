//! The store of packs (ADR 0027, ADR 0037): `<store>/<tree digest>/pack.img`, a read-only disk image
//! written from the pack's checked tree the first time a policy names it, and checked against the
//! SHA-256 in its stamp, `pack.img.sha256`, every time after. The tree is not kept.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ampoule_sandbox::DiskWriter;
use sha2::{Digest, Sha256};

use crate::unpack::unpack;
use crate::{Download, Pack, ToolchainError};

/// The packs on this machine, under one folder (`~/.chrysopoet/ampoule/toolchains`, which
/// `ampoule-data` gives).
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
    /// The flag an interruption sets; a pack's image stops being written when it is set (ADR 0056).
    interrupted: Arc<AtomicBool>,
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

/// Fetches `parts`, each checked against its SHA-256, unpacks them (leaving out the paths `omits`
/// names) into a folder of its own beside `dest`, lets `finish` add to the tree, checks the tree against `tree`, and moves it to `dest` in
/// one rename (ADR 0027, ADR 0028: the same for a pack and for the guest image). On any failure
/// nothing is kept. A `dest` another run put there first is taken as done.
pub fn fetch_into(
    parts: &[crate::Part],
    omits: &[String],
    tree: &str,
    dest: &Path,
    download: &dyn Download,
    finish: &dyn Fn(&Path) -> Result<(), ToolchainError>,
    progress: Progress<'_>,
) -> Result<(), ToolchainError> {
    let parent = dest.parent().expect("a destination has a parent");
    let made_parent = !parent.exists();
    fs::create_dir_all(parent).map_err(ToolchainError::StoreFailed)?;
    let what = Assembly { parts, omits, tree };
    let result = assemble_beside(&what, dest, parent, download, finish, progress);
    if result.is_err() && made_parent {
        // The folder this fetch made for the destination goes too, when nothing else is in it.
        let _ = fs::remove_dir(parent);
    }
    result
}

/// What [`fetch_into`] assembles: the parts, the paths left out, and the digest the tree must have.
struct Assembly<'a> {
    parts: &'a [crate::Part],
    omits: &'a [String],
    tree: &'a str,
}

/// The body of [`fetch_into`], in a work folder in `parent` that is removed when it returns.
fn assemble_beside(
    what: &Assembly<'_>,
    dest: &Path,
    parent: &Path,
    download: &dyn Download,
    finish: &dyn Fn(&Path) -> Result<(), ToolchainError>,
    progress: Progress<'_>,
) -> Result<(), ToolchainError> {
    let store = ToolchainError::StoreFailed;
    let work = tempfile::Builder::new()
        .prefix(".fetch-")
        .tempdir_in(parent)
        .map_err(store)?;
    let assembled = work.path().join("tree");
    fs::create_dir_all(&assembled).map_err(store)?;
    for (index, part) in what.parts.iter().enumerate() {
        progress(&format!(
            "part {} of {}: {}",
            index + 1,
            what.parts.len(),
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
        unpack(&file, part.layout, &assembled, what.omits)?;
        fs::remove_file(&file).map_err(store)?;
    }
    finish(&assembled)?;
    let found = ampoule_image::tree_digest(&assembled).map_err(store)?;
    if found != what.tree {
        return Err(ToolchainError::Mismatch {
            what: format!("the tree assembled for {}", dest.display()),
            expected: what.tree.to_string(),
            found,
        });
    }
    match fs::rename(&assembled, dest) {
        Ok(()) => Ok(()),
        Err(_) if dest.is_dir() => Ok(()),
        Err(error) => Err(store(error)),
    }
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

/// A pack that is ready to mount (ADR 0037): its image file, and the SHA-256 of that file, which the
/// stamp holds and a run's receipt names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackImage {
    /// The image file in the store.
    pub path: PathBuf,
    /// The SHA-256 of the image, as 64 lowercase hex digits.
    pub digest: String,
}

/// Makes `path` and everything under it removable, then removes it: a vendor's folder may be
/// read-only, and a read-only folder cannot be emptied.
fn remove_tree(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fn open_up(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = fs::symlink_metadata(path) else {
            return;
        };
        if meta.is_dir() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    open_up(&entry.path());
                }
            }
        }
    }
    #[cfg(unix)]
    open_up(path);
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

impl Store {
    /// The store under `root`, made when first written.
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store {
            root: root.into(),
            interrupted: Arc::new(AtomicBool::new(false)),
        }
    }

    /// This store, stopping a pack's image when `interrupted` is set (ADR 0056).
    pub fn with_interrupt(mut self, interrupted: Arc<AtomicBool>) -> Store {
        self.interrupted = interrupted;
        self
    }

    /// The image file `pack` has, or will have, in the store.
    pub fn image(&self, pack: &Pack) -> PathBuf {
        self.root.join(&pack.tree).join("pack.img")
    }

    /// The stamp of `pack`'s image: a file holding the image's SHA-256, written after the image.
    fn stamp(&self, pack: &Pack) -> PathBuf {
        self.root.join(&pack.tree).join("pack.img.sha256")
    }

    /// The stamped digest of the pack's image, if the stamp is there and is a digest.
    fn stamped(&self, pack: &Pack) -> Option<String> {
        let text = fs::read_to_string(self.stamp(pack)).ok()?;
        let digest = text.trim();
        (digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| digest.to_string())
    }

    /// The image of `pack`, ready to mount: fetched, written and stamped the first time, and checked
    /// against its stamp every time after. An image that is there and is not its stamp is
    /// [`ToolchainError::Mismatch`]: it is not used, and not removed, so its change can be looked at.
    pub fn ensure(
        &self,
        pack: &Pack,
        download: &dyn Download,
        writer: &dyn DiskWriter,
        progress: Progress<'_>,
    ) -> Result<PackImage, ToolchainError> {
        let image = self.fetch_missing(pack, download, writer, progress)?;
        self.check(pack)?;
        Ok(image)
    }

    /// The image of `pack`, fetched, written and stamped if this machine does not have it yet. An
    /// image that is already there is not checked here: call [`Store::check`] (or
    /// [`Store::check_in_background`]) before any command uses it. An image with no stamp is not
    /// trusted: it is removed and made again from the checked parts.
    pub fn fetch_missing(
        &self,
        pack: &Pack,
        download: &dyn Download,
        writer: &dyn DiskWriter,
        progress: Progress<'_>,
    ) -> Result<PackImage, ToolchainError> {
        let path = self.image(pack);
        if path.is_file() {
            if let Some(digest) = self.stamped(pack) {
                return Ok(PackImage { path, digest });
            }
            fs::remove_file(&path).map_err(ToolchainError::StoreFailed)?;
        }
        self.fetch(pack, download, writer, progress)
    }

    /// Checks the pack's image against its stamp: the SHA-256 of the file is read once. An image that
    /// is not its stamp is [`ToolchainError::Mismatch`].
    pub fn check(&self, pack: &Pack) -> Result<(), ToolchainError> {
        let path = self.image(pack);
        let expected = self.stamped(pack).ok_or_else(|| {
            ToolchainError::StoreFailed(io::Error::other(format!(
                "the image {} has no stamp",
                path.display()
            )))
        })?;
        let found = sha256_of(&path).map_err(ToolchainError::StoreFailed)?;
        if found != expected {
            return Err(ToolchainError::Mismatch {
                what: path.display().to_string(),
                expected,
                found,
            });
        }
        Ok(())
    }

    /// Checks `packs` on threads of their own, while the caller goes on (such as booting a guest),
    /// and returns the check to wait for before any command uses them (ADR 0027).
    pub fn check_in_background(&self, packs: &[Pack]) -> PackCheck {
        let handles = packs
            .iter()
            .map(|pack| {
                let (store, pack) = (self.clone(), pack.clone());
                std::thread::spawn(move || store.check(&pack))
            })
            .collect();
        PackCheck { handles }
    }

    /// Fetches, checks and unpacks every part into a folder of its own, checks the tree, writes the
    /// tree as an image and its stamp, and removes the tree. On any failure nothing is kept.
    fn fetch(
        &self,
        pack: &Pack,
        download: &dyn Download,
        writer: &dyn DiskWriter,
        progress: Progress<'_>,
    ) -> Result<PackImage, ToolchainError> {
        let label = format!("{}@{}", pack.tool, pack.version);
        let dir = self.root.join(&pack.tree);
        let me = std::process::id();
        let tree = dir.join(format!(".tree-{me}"));
        let result = (|| {
            fetch_into(
                &pack.parts,
                &pack.omits,
                &pack.tree,
                &tree,
                download,
                &|tree| write_scripts(pack, tree),
                &|line| progress(&format!("fetching {label} for the guest, {line}")),
            )?;
            progress(&format!("writing the disk image of {label}"));
            let part = dir.join(format!(".pack-{me}.img"));
            let written =
                writer
                    .write(&tree, &part, &self.interrupted)
                    .map_err(|error| match error {
                        ampoule_sandbox::Error::GrantEntryUnsupported { entry, .. } => {
                            ToolchainError::Invalid {
                                detail: format!(
                                    "{} has a name a disk image cannot hold",
                                    entry.display()
                                ),
                            }
                        }
                        ampoule_sandbox::Error::Interrupted => ToolchainError::Interrupted,
                        other => ToolchainError::StoreFailed(io::Error::other(other.to_string())),
                    })?;
            let image = self.image(pack);
            let stamp_part = dir.join(format!(".stamp-{me}"));
            fs::write(&stamp_part, format!("{}\n", written.digest))
                .and_then(|()| fs::rename(&part, &image))
                .and_then(|()| fs::rename(&stamp_part, self.stamp(pack)))
                .map_err(ToolchainError::StoreFailed)?;
            Ok(PackImage {
                path: image,
                digest: written.digest,
            })
        })();
        let _ = remove_tree(&tree);
        if result.is_err() {
            let _ = fs::remove_file(dir.join(format!(".pack-{me}.img")));
            let _ = fs::remove_file(dir.join(format!(".stamp-{me}")));
            let _ = fs::remove_dir(&dir);
        }
        result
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
            unpack(&file, part.layout, into, &pack.omits)?;
        }
        write_scripts(pack, into)?;
        ampoule_image::tree_digest(into).map_err(store)
    }
}

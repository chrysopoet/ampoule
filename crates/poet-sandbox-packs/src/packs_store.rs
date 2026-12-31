//! The packs on this machine: `<root>/<potion digest>/pack.img`, a read-only disk of the pack's
//! tree, with its sidecar `pack.img.sidecar` and its stamp `pack.img.sha256` (the SHA-256 of the
//! image and of the sidecar, and the producer of the disk). The first time a policy names a pack, potion's installer builds it in
//! the install world, potion's store keeps it in a work folder (in the system's temporary folder,
//! outside the products' data folder) and writes its tree back, checked against its digest, and the
//! tree is written as the disk; the work folder is removed. Every time after, the image and the
//! sidecar are checked against the stamp.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use crate::core::{
    hex, Digest, EnsureError, InstallWorld, Kind, LockedPack, NoHost, Store, StoreError,
};
use crate::store::FolderStore;
use poet_sandbox::{sidecar_path, DiskWriter, PackMount};
use sha2::{Digest as _, Sha256};

use crate::case::Hdiutil;
use crate::{bins, installer, lock_file as lock, scripts, work_folder, PackError, PackRef};

/// The packs on this machine, under one folder (`~/.chrysopoet/poet-sandbox/toolchains`, which
/// `poet-sandbox-data` gives).
#[derive(Debug, Clone)]
pub struct Packs {
    root: PathBuf,
    work: PathBuf,
    interrupted: Arc<AtomicBool>,
    hdiutil: Hdiutil,
}

/// A pack ready to mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyPack {
    /// The pack.
    pub reference: PackRef,
    /// potion's digest of it, as the lock names it, in hex.
    pub digest: String,
    /// The disk image on this machine.
    pub image: PathBuf,
    /// The SHA-256 of the image, from its stamp.
    pub image_digest: String,
    /// The folders of the pack that go on `PATH`.
    pub bins: Vec<String>,
}

impl ReadyPack {
    /// The pack as the core's request mounts it.
    pub fn mount(&self) -> PackMount {
        PackMount {
            tool: self.reference.kind.name().to_string(),
            version: self.reference.version.clone(),
            digest: self.digest.clone(),
            image: self.image.clone(),
            image_digest: self.image_digest.clone(),
            bins: self.bins.clone(),
        }
    }
}

/// What a kept pack's stamp holds.
struct Stamp {
    /// The SHA-256 of the image.
    image: String,
    /// The SHA-256 of the sidecar.
    sidecar: String,
    /// What wrote the disk, as [`DiskWriter::producer`] named it.
    producer: String,
}

struct Lookup {
    locked: Option<LockedPack>,
    kept: Option<(LockedPack, String)>,
    ambiguous: bool,
}

/// Checks of packs that run while the caller goes on: [`PackCheck::wait`] gives the first failure.
#[derive(Debug)]
pub struct PackCheck {
    handles: Vec<std::thread::JoinHandle<Result<(), PackError>>>,
}

impl PackCheck {
    /// Waits for every check, and returns the first that failed.
    pub fn wait(self) -> Result<(), PackError> {
        let mut first = Ok(());
        for handle in self.handles {
            let result = handle.join().unwrap_or_else(|_| {
                Err(PackError::StoreFailed(io::Error::other(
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

pub(crate) fn sha256_of(path: &Path) -> io::Result<String> {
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

fn store_error(error: StoreError) -> PackError {
    match error {
        StoreError::FolderIgnoresCase => PackError::CaseUnavailable {
            detail: "potion's store found that the work folder ignores case".to_string(),
        },
        other => PackError::StoreFailed(io::Error::other(format!("potion's store: {other:?}"))),
    }
}

impl Packs {
    /// The packs under `root`, made when first written.
    pub fn new(root: impl Into<PathBuf>) -> Packs {
        Packs {
            root: root.into(),
            work: std::env::temp_dir(),
            interrupted: Arc::new(AtomicBool::new(false)),
            hdiutil: Hdiutil::default(),
        }
    }

    /// These packs, stopping a pack's image when `interrupted` is set.
    pub fn with_interrupt(mut self, interrupted: Arc<AtomicBool>) -> Packs {
        self.interrupted = interrupted;
        self
    }

    /// These packs, made in a work folder under `work` in place of the system's temporary folder.
    /// It must be outside the products' data folder: the install world makes the folder a
    /// workspace, and a workspace is never inside that folder.
    pub fn with_work_folder(mut self, work: impl Into<PathBuf>) -> Packs {
        self.work = work.into();
        self
    }

    /// These packs, with `hdiutil` as the program that makes a case-sensitive folder on macOS.
    pub fn with_hdiutil(mut self, hdiutil: Hdiutil) -> Packs {
        self.hdiutil = hdiutil;
        self
    }

    /// The image file of the pack of digest `digest` (hex).
    pub fn image(&self, digest: &str) -> PathBuf {
        self.root.join(digest).join("pack.img")
    }

    fn stamp(&self, digest: &str) -> PathBuf {
        self.root.join(digest).join("pack.img.sha256")
    }

    /// The stamp of the pack of digest `digest`: the SHA-256 of its image and of its sidecar, and
    /// the producer of the disk ([`DiskWriter::producer`]), one line each. A stamp of another form
    /// is not believed.
    fn stamped(&self, digest: &str) -> Option<Stamp> {
        let text = fs::read_to_string(self.stamp(digest)).ok()?;
        let hex = |line: &str| {
            (line.len() == 64
                && line
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
            .then(|| line.to_string())
        };
        let mut lines = text.lines();
        let found = Stamp {
            image: hex(lines.next()?)?,
            sidecar: hex(lines.next()?)?,
            producer: lines.next().filter(|line| !line.is_empty())?.to_string(),
        };
        lines.next().is_none().then_some(found)
    }

    fn image_digest(&self, row: &LockedPack, producer: &str) -> Option<String> {
        let digest = hex(&row.digest);
        let image = self.image(&digest);
        let stamp = self.stamped(&digest)?;
        (stamp.producer == producer && image.is_file() && sidecar_path(&image).is_file())
            .then_some(stamp.image)
    }

    fn lookup(
        &self,
        reference: &PackRef,
        lock: Option<&Path>,
        producer: &str,
    ) -> Result<Lookup, PackError> {
        let arch = std::env::consts::ARCH;
        if let Some(path) = lock {
            if let Some(row) = lock::read_lock(path)?
                .find(reference.kind, arch)
                .filter(|p| p.version == reference.version)
            {
                // A pin always wins, even if its image is missing.
                return Ok(Lookup {
                    locked: Some(row.clone()),
                    kept: self
                        .image_digest(row, producer)
                        .map(|image| (row.clone(), image)),
                    ambiguous: false,
                });
            }
        }
        let mut result = Lookup {
            locked: None,
            kept: None,
            ambiguous: false,
        };
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(result),
            Err(e) => return Err(PackError::StoreFailed(e)),
        };
        for entry in entries {
            let entry = entry.map_err(PackError::StoreFailed)?;
            if !entry.file_type().map_err(PackError::StoreFailed)?.is_dir() {
                continue;
            }
            let Ok(identity) = lock::read_lock(&entry.path().join("pack.lock")) else {
                continue;
            };
            let [row] = identity.packs() else { continue };
            if row.kind != reference.kind
                || row.version != reference.version
                || row.arch != arch
                || entry.file_name() != std::ffi::OsStr::new(&hex(&row.digest))
            {
                continue;
            }
            if let Some(image) = self.image_digest(row, producer) {
                if result.kept.is_some() {
                    result.kept = None;
                    result.ambiguous = true;
                    break;
                }
                result.kept = Some((row.clone(), image));
            }
        }
        Ok(result)
    }

    /// Preview availability without writing a workspace lock or a check record.
    pub fn cached(
        &self,
        reference: &PackRef,
        lock: Option<&Path>,
        writer: &dyn DiskWriter,
    ) -> Result<bool, PackError> {
        Ok(lock.is_some()
            && self
                .lookup(reference, lock, &writer.producer())?
                .kept
                .is_some())
    }

    /// The pack `reference`, ready to mount. With its row in the lock at `lock` (same kind,
    /// architecture and version) and its image kept by `writer`'s producer, nothing is installed;
    /// an image another producer wrote is written again. The image is checked by
    /// [`Packs::check`] before a command uses it. Otherwise potion's installer builds it in `world`:
    /// a locked pack must come out with its locked digest ([`PackError::Mismatch`] if not), and an
    /// unlocked one is put in the lock with the digest it came out with. Without a world, a pack
    /// that is not kept is [`PackError::NoInstallWorld`]. A kept pack without a lock
    /// path or with ambiguous candidates needs a pin ([`PackError::NotLocked`]).
    pub fn ensure(
        &self,
        reference: &PackRef,
        lock: Option<&Path>,
        world: Option<&dyn InstallWorld>,
        writer: &dyn DiskWriter,
        progress: &dyn Fn(&str),
    ) -> Result<ReadyPack, PackError> {
        let arch = std::env::consts::ARCH;
        let Lookup {
            locked,
            kept,
            ambiguous,
        } = self.lookup(reference, lock, &writer.producer())?;
        if world.is_none() && (ambiguous || (lock.is_none() && kept.is_some())) {
            return Err(PackError::NotLocked {
                reference: reference.text(),
            });
        }
        let ready = |digest: String, image_digest: String| ReadyPack {
            reference: reference.clone(),
            image: self.image(&digest),
            digest,
            image_digest,
            bins: bins(reference.kind, &reference.version, arch),
        };
        if let (Some(path), Some((row, image))) = (lock, kept) {
            let pack = ready(hex(&row.digest), image);
            if locked.is_none() {
                self.check(&pack)?;
                lock::add_to_lock(path, &row)?;
            }
            return Ok(pack);
        }
        let world = world.ok_or_else(|| PackError::NoInstallWorld {
            reference: reference.text(),
        })?;
        progress(&format!(
            "installing {reference} for the guest, in the install world: only the first run on this \
             machine does this, the image is kept"
        ));
        let digest = self.install(reference, locked.as_ref(), world, writer, progress)?;
        let hex_digest = hex(&digest.0);
        if locked.is_none() {
            if let Some(path) = lock {
                lock::add_to_lock(
                    path,
                    &LockedPack {
                        kind: reference.kind,
                        version: reference.version.clone(),
                        arch: arch.to_string(),
                        digest: digest.0,
                    },
                )?;
            }
        }
        Ok(ready(hex_digest, digest.1))
    }

    /// Installs the pack in a work folder, writes its tree back from potion's store, adds the
    /// userland's scripts, and writes the image and its stamp. Gives potion's digest and the image's.
    fn install(
        &self,
        reference: &PackRef,
        locked: Option<&LockedPack>,
        world: &dyn InstallWorld,
        writer: &dyn DiskWriter,
        progress: &dyn Fn(&str),
    ) -> Result<(Digest, String), PackError> {
        let arch = std::env::consts::ARCH;
        fs::create_dir_all(&self.root).map_err(PackError::StoreFailed)?;
        let work = work_folder(&self.work, &self.root, reference.kind, &self.hdiutil)?;
        let store = FolderStore::new(work.path().join("store"));
        let scratch = work.path().join("install");
        fs::create_dir_all(&scratch).map_err(PackError::StoreFailed)?;
        let installer = installer(reference.kind);
        let started = Instant::now();
        let digest = match locked {
            Some(locked) => {
                crate::core::ensure(locked, &NoHost, &store, &*installer, world, &scratch)
                    .map_err(|error| match error {
                        EnsureError::Plan(plan) => PackError::Unknown {
                            reference: reference.text(),
                            reason: format!("its installer gives no plan: {plan:?}"),
                        },
                        EnsureError::KindDiffers => PackError::Unknown {
                            reference: reference.text(),
                            reason: "the installer is of another kind".to_string(),
                        },
                        EnsureError::Install(cause) => PackError::InstallFailed {
                            reference: reference.text(),
                            cause,
                        },
                        EnsureError::Store(error) => store_error(error),
                        EnsureError::DigestDiffers { got } => PackError::Mismatch {
                            what: format!("the pack {reference} as it was installed"),
                            expected: hex(&locked.digest),
                            found: hex(&got),
                        },
                    })?;
                locked.digest
            }
            None => {
                crate::core::install_pack(
                    &*installer,
                    world,
                    &store,
                    &reference.version,
                    arch,
                    &scratch,
                )
                .map_err(|error| match error {
                    crate::core::PackError::Plan(plan) => PackError::Unknown {
                        reference: reference.text(),
                        reason: format!("its installer gives no plan: {plan:?}"),
                    },
                    crate::core::PackError::Install(cause) => PackError::InstallFailed {
                        reference: reference.text(),
                        cause,
                    },
                    crate::core::PackError::Store(error) => store_error(error),
                })?
                .digest
            }
        };
        progress(&format!(
            "installed {reference} in {} s",
            started.elapsed().as_secs()
        ));
        let tree = work.path().join("tree");
        store.write_tree(&digest, &tree).map_err(store_error)?;
        if reference.kind == Kind::Userland {
            let pack = format!("/toolchains/{}", reference.kind.name());
            scripts::write(&tree, &pack).map_err(PackError::StoreFailed)?;
        }
        progress(&format!("writing the disk image of {reference}"));
        let name = hex(&digest);
        let dir = self.root.join(&name);
        fs::create_dir_all(&dir).map_err(PackError::StoreFailed)?;
        let me = std::process::id();
        let part = dir.join(format!(".pack-{me}.img"));
        let stamp_part = dir.join(format!(".stamp-{me}"));
        let result = (|| {
            let written =
                writer
                    .write(&tree, &part, &self.interrupted)
                    .map_err(|error| match error {
                        poet_sandbox::Error::Interrupted => PackError::Interrupted,
                        other => PackError::StoreFailed(io::Error::other(other.to_string())),
                    })?;
            let image = self.image(&name);
            let stamp = format!(
                "{}\n{}\n{}\n",
                written.digest,
                written.sidecar_digest,
                writer.producer()
            );
            fs::write(&stamp_part, stamp)
                .and_then(|()| fs::rename(&part, &image))
                .and_then(|()| fs::rename(sidecar_path(&part), sidecar_path(&image)))
                .and_then(|()| fs::rename(&stamp_part, self.stamp(&name)))
                .map_err(PackError::StoreFailed)?;
            lock::add_to_lock(
                &dir.join("pack.lock"),
                &LockedPack {
                    kind: reference.kind,
                    version: reference.version.clone(),
                    arch: arch.to_string(),
                    digest,
                },
            )?;
            Ok(written.digest)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
            let _ = fs::remove_file(sidecar_path(&part));
            let _ = fs::remove_file(&stamp_part);
            let _ = fs::remove_dir(&dir);
        }
        Ok((digest, result?))
    }

    /// Checks the pack's image and its sidecar against its stamp: the SHA-256 of each file is read
    /// once. A file that is not its stamp is [`PackError::Mismatch`]; it is not removed, so its
    /// change can be looked at.
    pub fn check(&self, pack: &ReadyPack) -> Result<(), PackError> {
        let Stamp { image, sidecar, .. } = self.stamped(&pack.digest).ok_or_else(|| {
            PackError::StoreFailed(io::Error::other(format!(
                "the image {} has no stamp",
                pack.image.display()
            )))
        })?;
        let files = [
            (pack.image.clone(), image),
            (sidecar_path(&pack.image), sidecar),
        ];
        // Files unchanged since their last passing check are not read again: any write to one, or
        // a file put in its place, moves its change time or its inode.
        let seen = checked_path(&pack.image);
        let now = identity_of(&files);
        if now.is_some() && fs::read_to_string(&seen).ok() == now {
            return Ok(());
        }
        for (path, expected) in &files {
            let found = sha256_of(path).map_err(PackError::StoreFailed)?;
            if &found != expected {
                let _ = fs::remove_file(&seen);
                return Err(PackError::Mismatch {
                    what: path.display().to_string(),
                    expected: expected.clone(),
                    found,
                });
            }
        }
        // Read again after the hashes, so a change while they were read is never recorded.
        if let Some(identity) = identity_of(&files).filter(|after| Some(after) == now.as_ref()) {
            let _ = fs::write(&seen, identity);
        }
        Ok(())
    }

    /// Checks `packs` on threads of their own, while the caller goes on (such as booting a guest),
    /// and returns the check to wait for before any command uses them.
    pub fn check_in_background(&self, packs: &[ReadyPack]) -> PackCheck {
        let handles = packs
            .iter()
            .map(|pack| {
                let (store, pack) = (self.clone(), pack.clone());
                std::thread::spawn(move || store.check(&pack))
            })
            .collect();
        PackCheck { handles }
    }
}

/// Where a pack's image records what its files were at its last passing check.
fn checked_path(image: &Path) -> PathBuf {
    let mut name = image.as_os_str().to_owned();
    name.push(".checked");
    PathBuf::from(name)
}

/// What identifies each file as it is now: its size, inode and change time. `None` where a system
/// does not give them, so every check reads the files.
fn identity_of(files: &[(PathBuf, String)]) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mut out = String::new();
        for (path, expected) in files {
            let meta = fs::symlink_metadata(path).ok()?;
            out.push_str(&format!(
                "{} {} {} {}.{} {}\n",
                expected,
                meta.len(),
                meta.ino(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.dev()
            ));
        }
        Some(out)
    }
    #[cfg(not(unix))]
    {
        let _ = files;
        None
    }
}

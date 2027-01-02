//! The lock and the host as a cache (ADR f4mr, in the repository's `docs/adr/`).
//!
//! A [`Lock`] names each pack a project uses by its kind, version, architecture and digest. It is
//! text the caller keeps beside the project: [`Lock::render`] writes it, [`Lock::parse`] reads it
//! back and refuses anything that is not exactly its form. [`check`] says which locked packs the
//! store holds whole. [`ensure`] gives one locked pack from the cheapest place that has it: the
//! store, then a folder on the host whose digest is the locked one, then the install world.

use std::path::{Path, PathBuf};

use super::install::{
    from_hex, install_with, Digest, InstallWorld, Installer, Kept, PackError, Stage, Store,
    StoreError,
};
use super::{exact_version, hex, Kind, Pack, PlanError};

/// The version of the lock's format, written as `lock = 1`.
pub const FORMAT: i64 = 1;

/// The most bytes a lock may have. A larger one is refused: the file is not trusted, and a lock of
/// every kind and architecture is a few hundred bytes.
pub const MAX_LOCK_BYTES: usize = 64 * 1024;

/// One pack of a lock.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LockedPack {
    /// The kind of toolchain.
    pub kind: Kind,
    /// The exact version, `X.Y.Z`.
    pub version: String,
    /// The architecture, as `uname -m` names it.
    pub arch: String,
    /// The digest of the pack's image.
    pub digest: Digest,
}

/// The packs a project uses, each by its digest. At most one pack of each kind and architecture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lock {
    packs: Vec<LockedPack>,
}

/// A field of a locked pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// `kind`
    Kind,
    /// `version`
    Version,
    /// `arch`
    Arch,
    /// `digest`
    Digest,
}

/// Why a lock was refused. Each case is a constant identity, never text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockError {
    /// Larger than [`MAX_LOCK_BYTES`].
    TooLarge,
    /// Not UTF-8, or not TOML.
    NotToml,
    /// `lock = 1` is missing, or names another version of the format.
    Format,
    /// A key other than `lock` and `pack` at the top, or a `pack` that is not an array of tables.
    UnknownKey,
    /// The pack at `index` (from 0) lacks `field`.
    Missing {
        /// The pack's place in the lock.
        index: usize,
        /// The field it lacks.
        field: Field,
    },
    /// The pack at `index` has `field`, but not in its form: an unknown kind, a version that is not
    /// `X.Y.Z`, an architecture that is not one word, a digest that is not 64 lowercase hex digits.
    Bad {
        /// The pack's place in the lock.
        index: usize,
        /// The field that is wrong.
        field: Field,
    },
    /// The pack at `index` has a key that is not one of its fields.
    UnknownField {
        /// The pack's place in the lock.
        index: usize,
    },
    /// The pack at `index` has the kind and architecture of an earlier one.
    Duplicate {
        /// The pack's place in the lock.
        index: usize,
    },
}

/// An architecture is one word of lowercase letters, digits and `_`, as `uname -m` prints it.
fn arch_ok(arch: &str) -> bool {
    !arch.is_empty()
        && arch.len() <= 32
        && arch
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Lock {
    /// An empty lock.
    pub fn new() -> Lock {
        Lock::default()
    }

    /// The lock of `packs`, as `install_pack` gave them.
    pub fn of(packs: &[Pack]) -> Result<Lock, LockError> {
        let mut lock = Lock::new();
        for (index, pack) in packs.iter().enumerate() {
            let locked = LockedPack {
                kind: pack.plan.kind,
                version: pack.plan.version.clone(),
                arch: pack.plan.arch.clone(),
                digest: pack.digest,
            };
            lock.insert(index, locked)?;
        }
        Ok(lock)
    }

    fn insert(&mut self, index: usize, pack: LockedPack) -> Result<(), LockError> {
        if self
            .packs
            .iter()
            .any(|p| p.kind == pack.kind && p.arch == pack.arch)
        {
            return Err(LockError::Duplicate { index });
        }
        self.packs.push(pack);
        self.packs
            .sort_by(|a, b| (a.kind, &a.arch).cmp(&(b.kind, &b.arch)));
        Ok(())
    }

    /// The packs, ordered by kind and architecture.
    pub fn packs(&self) -> &[LockedPack] {
        &self.packs
    }

    /// The pack of `kind` for `arch`, if the lock has one.
    pub fn find(&self, kind: Kind, arch: &str) -> Option<&LockedPack> {
        self.packs.iter().find(|p| p.kind == kind && p.arch == arch)
    }

    /// The lock as text. The same lock always gives the same text, and [`Lock::parse`] reads it
    /// back as the same lock.
    pub fn render(&self) -> String {
        let mut text = String::from(
            "# The packs this project uses, each by its digest. Written by poet-sandbox-packs.\nlock = 1\n",
        );
        for p in &self.packs {
            text.push_str(&format!(
                "\n[[pack]]\nkind = \"{}\"\nversion = \"{}\"\narch = \"{}\"\ndigest = \"{}\"\n",
                p.kind.name(),
                p.version,
                p.arch,
                hex(&p.digest)
            ));
        }
        text
    }

    /// Reads a lock. The bytes are not trusted: anything that is not exactly the form
    /// [`Lock::render`] writes (comments and spacing aside) is refused, and it never panics.
    pub fn parse(bytes: &[u8]) -> Result<Lock, LockError> {
        if bytes.len() > MAX_LOCK_BYTES {
            return Err(LockError::TooLarge);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| LockError::NotToml)?;
        let table: toml::Table = text.parse().map_err(|_| LockError::NotToml)?;
        if table.get("lock").and_then(toml::Value::as_integer) != Some(FORMAT) {
            return Err(LockError::Format);
        }
        if table.keys().any(|k| k != "lock" && k != "pack") {
            return Err(LockError::UnknownKey);
        }
        let mut lock = Lock::new();
        let packs = match table.get("pack") {
            None => return Ok(lock),
            Some(toml::Value::Array(packs)) => packs,
            Some(_) => return Err(LockError::UnknownKey),
        };
        for (index, value) in packs.iter().enumerate() {
            let pack = value.as_table().ok_or(LockError::UnknownKey)?;
            if pack
                .keys()
                .any(|k| !matches!(k.as_str(), "kind" | "version" | "arch" | "digest"))
            {
                return Err(LockError::UnknownField { index });
            }
            let text_of = |name: &str, field| match pack.get(name) {
                None => Err(LockError::Missing { index, field }),
                Some(v) => v.as_str().ok_or(LockError::Bad { index, field }),
            };
            let bad = |field| LockError::Bad { index, field };
            let kind_name = text_of("kind", Field::Kind)?;
            let kind = Kind::ALL
                .into_iter()
                .find(|k| k.name() == kind_name)
                .ok_or(bad(Field::Kind))?;
            let version = text_of("version", Field::Version)?;
            if exact_version(version).as_deref() != Some(version) {
                return Err(bad(Field::Version));
            }
            let arch = text_of("arch", Field::Arch)?;
            if !arch_ok(arch) {
                return Err(bad(Field::Arch));
            }
            let digest = from_hex(text_of("digest", Field::Digest)?).ok_or(bad(Field::Digest))?;
            lock.insert(
                index,
                LockedPack {
                    kind,
                    version: version.to_string(),
                    arch: arch.to_string(),
                    digest,
                },
            )?;
        }
        Ok(lock)
    }
}

/// Whether the store holds each locked pack whole, in the order of [`Lock::packs`].
pub fn check(lock: &Lock, store: &dyn Store) -> Vec<Result<(), StoreError>> {
    lock.packs.iter().map(|p| store.check(&p.digest)).collect()
}

/// The next action for one locked pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
    /// The digest is available for use.
    Use,
    /// Resolve a missing or outdated pack through [ensure].
    Ensure,
    /// Use a reader compatible with this newer format.
    UpgradeReader,
    /// Inspect the damaged image before deciding whether to replace it.
    InspectImage,
    /// Resolve the reported storage problem before checking again.
    InspectStore,
}

/// A check bound to the lock entry it describes.
#[derive(Debug, PartialEq, Eq)]
pub struct PackCheck<'a> {
    /// Kind, architecture, version and digest.
    pub pack: &'a LockedPack,
    /// Whether the store holds the pack whole.
    pub available: Result<(), StoreError>,
    /// Suggested next step.
    pub recovery: Recovery,
}

/// Check every pack even if a sibling entry cannot be read.
pub fn check_named<'a>(lock: &'a Lock, store: &dyn Store) -> Vec<PackCheck<'a>> {
    lock.packs
        .iter()
        .map(|pack| {
            let available = store.check(&pack.digest);
            let recovery = match &available {
                Ok(()) => Recovery::Use,
                Err(StoreError::NotFound | StoreError::Outdated) => Recovery::Ensure,
                Err(StoreError::Newer) => Recovery::UpgradeReader,
                Err(StoreError::Corrupt) => Recovery::InspectImage,
                Err(_) => Recovery::InspectStore,
            };
            PackCheck {
                pack,
                available,
                recovery,
            }
        })
        .collect()
}

/// Candidate images absent from every supplied lock. This does not establish
/// that the caller has supplied all active locks.
#[derive(Debug, PartialEq, Eq)]
pub struct UnusedReview {
    /// Number of lock files supplied, including empty ones.
    pub locks: usize,
    /// Total entries examined, including shared references.
    pub references: usize,
    /// Stored images with no supplied digest reference, oldest first.
    pub candidates: Vec<Kept>,
}

impl UnusedReview {
    /// Recheck a candidate against a freshly loaded, complete inventory and
    /// current store metadata. Coordinate lock changes through removal.
    pub fn still_unused(
        &self,
        candidate: &Kept,
        store: &dyn Store,
        current: &[Lock],
    ) -> Result<bool, StoreError> {
        Ok(self.candidates.contains(candidate) && unused(store, current)?.contains(candidate))
    }
}

/// Inspect the scope of an [unused] query without removing anything.
pub fn review_unused(store: &dyn Store, locks: &[Lock]) -> Result<UnusedReview, StoreError> {
    Ok(UnusedReview {
        locks: locks.len(),
        references: locks.iter().map(|lock| lock.packs.len()).sum(),
        candidates: unused(store, locks)?,
    })
}

/// The packs the store keeps that none of `locks` names, the earliest kept first: what a caller
/// may [remove](Store::remove) once `locks` are every lock still in use on the machine. It
/// removes nothing itself.
pub fn unused(store: &dyn Store, locks: &[Lock]) -> Result<Vec<Kept>, StoreError> {
    let mut kept = store.list()?;
    let named = |k: &Kept| {
        locks
            .iter()
            .flat_map(|l| &l.packs)
            .any(|p| p.digest == k.digest)
    };
    kept.retain(|k| !named(k));
    kept.sort_by_key(|k| (k.kept, k.digest));
    Ok(kept)
}

/// A folder on the host that holds a toolchain laid out as a pack, and its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFolder {
    /// The folder.
    pub folder: PathBuf,
    /// The digest of its tree, as the store would give it.
    pub digest: Digest,
}

/// The toolchains already on the host. potion uses one only when its digest is the locked one.
pub trait Host {
    /// The folder on the host that may hold `version` of `kind` for `arch`, with its digest, or
    /// `None` when the host has none or it cannot be read.
    fn find(&self, kind: Kind, version: &str, arch: &str) -> Option<HostFolder>;
}

/// A host with no toolchains: every pack comes from the store or the install world.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHost;

impl Host for NoHost {
    fn find(&self, _: Kind, _: &str, _: &str) -> Option<HostFolder> {
        None
    }
}

/// Where [`ensure`] found the pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ensured {
    /// The store already held it whole.
    Store,
    /// The host has it, in this folder, with the locked digest. Nothing was written.
    Host(PathBuf),
    /// The install world built it, and the store now holds it.
    Installed,
}

/// Why [`ensure`] gave no pack. Each case is a constant identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnsureError {
    /// The installer is of another kind than the locked pack.
    KindDiffers,
    /// The installer gave no plan.
    Plan(PlanError),
    /// The install world did not install it.
    Install(crate::InstallError),
    /// The store failed, or holds an image of that digest that does not check out.
    Store(StoreError),
    /// The install world built a pack of another digest. The store keeps it under that digest; the
    /// lock is not met.
    DigestDiffers {
        /// The digest the install gave.
        got: Digest,
    },
}

/// Gives the locked pack from the cheapest place that has it: the store when it holds it whole,
/// then a host folder whose digest is the locked one, then the install world, which builds it into
/// `scratch` (an empty folder the caller made) and keeps it in the store.
///
/// A store image of the digest that does not check out is an error, not a reason to install again:
/// the caller removes it. An image written in an older format is derived data out of date: it is
/// removed, and the pack is taken from the host or built again (ADR f4mr).
pub fn ensure(
    pack: &LockedPack,
    host: &dyn Host,
    store: &dyn Store,
    installer: &dyn Installer,
    world: &dyn InstallWorld,
    scratch: &Path,
) -> Result<Ensured, EnsureError> {
    ensure_with_progress(pack, host, store, installer, world, scratch, |_| {})
}

/// Run [ensure] with the same reuse and retry policy, reporting each step before it starts.
pub fn ensure_with_progress(
    pack: &LockedPack,
    host: &dyn Host,
    store: &dyn Store,
    installer: &dyn Installer,
    world: &dyn InstallWorld,
    scratch: &Path,
    mut progress: impl FnMut(Stage),
) -> Result<Ensured, EnsureError> {
    progress(Stage::StoreLookup);
    match store.check(&pack.digest) {
        Ok(()) => return Ok(Ensured::Store),
        Err(StoreError::NotFound) => {}
        Err(StoreError::Outdated) => match store.remove(&pack.digest) {
            Ok(_) | Err(StoreError::NotFound) => {}
            Err(e) => return Err(EnsureError::Store(e)),
        },
        Err(e) => return Err(EnsureError::Store(e)),
    }
    progress(Stage::HostLookup);
    if let Some(found) = host.find(pack.kind, &pack.version, &pack.arch) {
        if found.digest == pack.digest {
            return Ok(Ensured::Host(found.folder));
        }
    }
    if installer.kind() != pack.kind {
        return Err(EnsureError::KindDiffers);
    }
    let made = install_with(
        installer,
        world,
        store,
        &pack.version,
        &pack.arch,
        scratch,
        &mut progress,
    )
    .map_err(|e| match e {
        PackError::Plan(e) => EnsureError::Plan(e),
        PackError::Install(e) => EnsureError::Install(e),
        PackError::Store(e) => EnsureError::Store(e),
    })?;
    progress(Stage::Verification);
    if made.digest != pack.digest {
        return Err(EnsureError::DigestDiffers { got: made.digest });
    }
    Ok(Ensured::Installed)
}

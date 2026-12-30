//! Packs from their installers (ADR f4mr, in the repository's `docs/adr/`).
//!
//! An [`Installer`] gives a [`Plan`]: what to run, in which architecture, and the only hosts it may
//! reach. An [`InstallWorld`] runs the plan in a confined world and writes what the world changed
//! into an empty folder. A [`Store`] keeps that folder under its digest. [`install_pack`] puts the
//! three together. The core knows no sandbox and no image format: the ports are implemented by
//! other crates.

use std::path::Path;
use std::time::SystemTime;

use super::Kind;

/// The digest of a pack: the root digest of its image.
pub type Digest = [u8; 32];

/// The digest as lowercase hexadecimal, the name a store gives its image.
pub fn hex(digest: &Digest) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest that [`hex`] writes as `text`: 64 lowercase hexadecimal digits, or none.
pub fn from_hex(text: &str) -> Option<Digest> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut digest = [0u8; 32];
    for (i, pair) in bytes.chunks(2).enumerate() {
        digest[i] = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(digest)
}

/// What an installer must do, as data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The kind of toolchain the plan builds.
    pub kind: Kind,
    /// The exact version, `X.Y.Z`.
    pub version: String,
    /// The architecture of the world the plan runs in, as `uname -m` names it.
    pub arch: String,
    /// The program and its arguments. Run with no shell chosen by the caller.
    pub program: Vec<String>,
    /// The hosts the program may reach. Anything else is refused.
    pub hosts: Vec<String>,
}

/// Why an installer cannot give a plan. Each case is a constant identity, never text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    /// The version is not an exact `X.Y.Z`.
    BadVersion,
    /// The version is an exact `X.Y.Z`, but the installer pins no set of that version. Only an
    /// installer that pins what it installs, such as the userland's, gives it (ADR n5rb).
    UnknownVersion,
    /// The installer builds nothing for this architecture.
    UnsupportedArch,
}

/// One kind's installer: the official way to install a version, as a plan.
pub trait Installer {
    /// The kind this installer builds.
    fn kind(&self) -> Kind;

    /// The plan that installs `version` for `arch`.
    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError>;

    /// Whether its packs hold names that differ only in case, such as Linux's headers, so the
    /// folder they are installed into must tell them apart (ADR n5rb). False unless it says so.
    fn needs_case(&self) -> bool {
        false
    }
}

/// Why an install world did not give back what the plan wrote. Each case is a constant identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallError {
    /// The world refused a request for a host the plan does not allow.
    Refused,
    /// The program did not finish in the world's time limit.
    TimedOut,
    /// The program ran and exited with a failure.
    Failed {
        /// The exit code the program gave.
        exit: i32,
        /// The end of what the program wrote to its standard error, at most [`MAX_STDERR_BYTES`],
        /// as [`InstallError::failed`] keeps it: for a log, callers do not match on it. Empty when
        /// the world could not read it.
        stderr: String,
    },
    /// The world could not run at all. `detail` says why, for a person to read.
    Unavailable {
        /// What happened, for a log; callers do not match on it.
        detail: String,
    },
}

/// The most bytes of a failed program's standard error that [`InstallError::Failed`] keeps: its
/// end, where an installer says why it stopped.
pub const MAX_STDERR_BYTES: usize = 16 * 1024;

impl InstallError {
    /// The failure of a program that exited with `exit`, keeping the end of its standard error
    /// `stderr`: at most [`MAX_STDERR_BYTES`], from the start of a character, with any bytes that
    /// are not UTF-8 replaced. The one way a world makes `Failed`, so every world keeps the same.
    pub fn failed(exit: i32, stderr: &[u8]) -> InstallError {
        let mut tail = &stderr[stderr.len().saturating_sub(MAX_STDERR_BYTES)..];
        if tail.len() < stderr.len() {
            // Cut in the middle of a character: drop its continuation bytes.
            let skip = tail
                .iter()
                .take(3)
                .take_while(|&&b| b & 0xc0 == 0x80)
                .count();
            tail = &tail[skip..];
        }
        InstallError::Failed {
            exit,
            stderr: String::from_utf8_lossy(tail).into_owned(),
        }
    }
}

/// A confined world that runs a plan, reaching only the plan's hosts.
pub trait InstallWorld {
    /// Runs the plan and writes what the world changed into `into`, an empty folder.
    fn install(&self, plan: &Plan, into: &Path) -> Result<(), InstallError>;
}

/// Why a store could not keep or give back a pack. Each case is a constant identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// No pack of that digest is in the store.
    NotFound,
    /// A pack's image is there, but it does not check out.
    Corrupt,
    /// A pack's image is there, written in an older format than the store reads: derived data out
    /// of date, which [`crate::ensure`] removes and builds again (ADR f4mr).
    Outdated,
    /// A pack's image is there, written in a newer format than the store reads, by a newer store
    /// that may share the folder. It is left as it is (ADR f4mr).
    Newer,
    /// The disk is full while the pack is written.
    DiskFull,
    /// The folder a pack is to be installed or written into takes two names that differ only in
    /// case for one file, so a pack whose files differ so (as Linux's headers do) would lose some
    /// (ADR n5rb).
    FolderIgnoresCase,
    /// The folder a pack's tree is to be written into is already there (ADR f4mr).
    FolderExists,
    /// The folder's file system did not keep the pack's tree as it is: an entry's kind, mode, size,
    /// target or name came out other than the pack's (ADR f4mr). Nothing is left in the folder.
    FolderCannotHold {
        /// The path in the pack, from its root, of the first entry that came out otherwise; for a
        /// log, callers do not match on it.
        path: String,
    },
    /// Any other failure. `detail` says what, for a log.
    Io {
        /// What happened, for a log; callers do not match on it.
        detail: String,
    },
}

/// Keeps packs by digest.
pub trait Store {
    /// Keeps the folder as a pack and gives its digest. Keeping a folder that is already there gives
    /// the same digest and changes nothing.
    fn keep(&self, folder: &Path) -> Result<Digest, StoreError>;

    /// Checks that the pack of `digest` is in the store and whole. It does not read the files.
    fn check(&self, digest: &Digest) -> Result<(), StoreError>;

    /// Checks that `folder`, empty, can hold a pack whole before anything is installed into it: it
    /// tells apart two names that differ only in case (`FolderIgnoresCase` if not). It leaves the
    /// folder as it was (ADR n5rb).
    fn check_folder(&self, folder: &Path) -> Result<(), StoreError>;

    /// Writes the tree of the pack of `digest` into `into`, a folder that is not there yet in one
    /// that is: every folder, every file with its bytes and every symlink with its target, each with
    /// its mode (ADR f4mr). The tree appears at `into` whole, or nothing does.
    ///
    /// A pack missing is `NotFound`, one that does not check out `Corrupt`, and `into` already
    /// there `FolderExists`. A pack that holds names that differ only in case needs a folder that
    /// tells them apart (`FolderIgnoresCase`, ADR n5rb), a tree the folder's file system does not
    /// keep as it is, or one that holds a FIFO or a socket node, is `FolderCannotHold`, and bytes that are not those of the digest `Corrupt`.
    fn write_tree(&self, digest: &Digest, into: &Path) -> Result<(), StoreError>;

    /// Every pack the store keeps, with its size and the time it was kept, in no set order. An
    /// empty store, or one never written, holds none. It reads no pack and writes nothing.
    fn list(&self) -> Result<Vec<Kept>, StoreError>;

    /// Removes the pack of `digest` and gives the bytes it freed. No other pack shares them, so
    /// every other pack still checks out. A pack it does not hold is `NotFound`. A world that
    /// still maps the pack keeps reading it until it stops; the caller removes only packs no
    /// world uses (ADR f4mr).
    fn remove(&self, digest: &Digest) -> Result<u64, StoreError>;
}

/// Why a pack could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackError {
    /// The installer gave no plan.
    Plan(PlanError),
    /// The world did not install it.
    Install(InstallError),
    /// The store did not keep it.
    Store(StoreError),
}

/// A pack the store keeps, as [`Store::list`] gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    /// The pack's digest.
    pub digest: Digest,
    /// The bytes its image takes, which removing it frees.
    pub bytes: u64,
    /// When the store kept it. Ensuring a kept pack writes nothing (ADR f4mr), so no time of its
    /// last use is kept; which packs are still used is what the caller's locks say.
    pub kept: SystemTime,
}

/// A pack made by its installer: the plan it came from, and its digest in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    /// The plan the pack was installed by.
    pub plan: Plan,
    /// The digest the store keeps it under.
    pub digest: Digest,
}

/// The step about to run, so a failed attempt can be diagnosed without parsing logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Check for a previously published digest.
    StoreLookup,
    /// Check for a matching folder on this machine.
    HostLookup,
    /// Ask the installer for the requested version and architecture.
    Planning,
    /// Check that the scratch directory can represent the pack.
    Scratch,
    /// Acquire and install into scratch. The world exposes these as one operation.
    Installation,
    /// Publish the complete tree by digest.
    Publication,
    /// Compare the published digest with the lock.
    Verification,
}

/// Installs one version of a kind: plans it, runs the plan in the world into `scratch`, and keeps
/// the result in the store. `scratch` must be an empty folder the caller made. For an installer
/// whose packs hold names that differ only in case, the store first checks that `scratch` tells
/// them apart (ADR n5rb).
pub fn install_pack(
    installer: &dyn Installer,
    world: &dyn InstallWorld,
    store: &dyn Store,
    version: &str,
    arch: &str,
    scratch: &Path,
) -> Result<Pack, PackError> {
    install_with(installer, world, store, version, arch, scratch, |_| {})
}

pub(crate) fn install_with(
    installer: &dyn Installer,
    world: &dyn InstallWorld,
    store: &dyn Store,
    version: &str,
    arch: &str,
    scratch: &Path,
    mut progress: impl FnMut(Stage),
) -> Result<Pack, PackError> {
    progress(Stage::Planning);
    let plan = installer.plan(version, arch).map_err(PackError::Plan)?;
    if installer.needs_case() {
        progress(Stage::Scratch);
        store.check_folder(scratch).map_err(PackError::Store)?;
    }
    progress(Stage::Installation);
    world.install(&plan, scratch).map_err(PackError::Install)?;
    progress(Stage::Publication);
    let digest = store.keep(scratch).map_err(PackError::Store)?;
    Ok(Pack { plan, digest })
}

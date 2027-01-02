//! Fakes for the install ports: an install world that behaves as the test says, and an in-memory
//! store. Each fails on demand, so a caller's handling of a failure is tested without the network.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::core::{
    Digest, Host, HostFolder, InstallError, InstallWorld, Kept, Kind, Plan, Store, StoreError,
};

/// What the fake world does with a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Behaviour {
    /// Writes each file (path, bytes) into the folder, and succeeds.
    Writes(Vec<(String, Vec<u8>)>),
    /// Writes the files, then fails as if the connection were cut off partway through.
    CutOff(Vec<(String, Vec<u8>)>),
    /// Refuses a host the plan does not allow.
    Refuses,
    /// Never finishes; the world's time limit stops it.
    Hangs,
    /// Runs and exits with the code, saying so on standard error.
    ExitsWith(i32),
    /// The world cannot run at all.
    Unavailable,
}

/// An install world that does what its [`Behaviour`] says, and records each plan it was given.
#[derive(Debug)]
pub struct FakeWorld {
    behaviour: Behaviour,
    plans: RefCell<Vec<Plan>>,
}

impl FakeWorld {
    /// A world that behaves as `behaviour`.
    pub fn new(behaviour: Behaviour) -> FakeWorld {
        FakeWorld {
            behaviour,
            plans: RefCell::new(Vec::new()),
        }
    }

    /// The plans it was given, in order.
    pub fn plans(&self) -> Vec<Plan> {
        self.plans.borrow().clone()
    }
}

fn write_all(into: &Path, files: &[(String, Vec<u8>)]) -> Result<(), InstallError> {
    for (name, bytes) in files {
        let path = into.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(unavailable)?;
        }
        std::fs::write(&path, bytes).map_err(unavailable)?;
    }
    Ok(())
}

fn unavailable(e: std::io::Error) -> InstallError {
    InstallError::Unavailable {
        detail: e.to_string(),
    }
}

impl InstallWorld for FakeWorld {
    fn install(&self, plan: &Plan, into: &Path) -> Result<(), InstallError> {
        self.plans.borrow_mut().push(plan.clone());
        match &self.behaviour {
            Behaviour::Writes(files) => write_all(into, files),
            Behaviour::CutOff(files) => {
                write_all(into, files)?;
                Err(InstallError::failed(1, b"the connection was cut off\n"))
            }
            Behaviour::Refuses => Err(InstallError::Refused),
            Behaviour::Hangs => Err(InstallError::TimedOut),
            Behaviour::ExitsWith(exit) => Err(InstallError::failed(
                *exit,
                format!("the fake program exited with {exit}\n").as_bytes(),
            )),
            Behaviour::Unavailable => Err(InstallError::Unavailable {
                detail: "the fake world is not there".to_string(),
            }),
        }
    }
}

/// The files of a folder, by name, in order.
type Files = Vec<(String, Vec<u8>)>;

/// An in-memory store that keeps the digest of each folder it is given, and fails on demand.
#[derive(Debug, Default)]
pub struct FakeStore {
    kept: RefCell<BTreeMap<Digest, (Files, SystemTime)>>,
    keeps: RefCell<u64>,
    fail_with: Option<StoreError>,
    check_fails_with: Option<StoreError>,
    folder_fails_with: Option<StoreError>,
    tree_fails_with: Option<StoreError>,
    checks: RefCell<usize>,
    outdated: RefCell<BTreeSet<Digest>>,
}

impl FakeStore {
    /// An empty store.
    pub fn new() -> FakeStore {
        FakeStore::default()
    }

    /// A store whose every `keep` fails with `error`.
    pub fn failing(error: StoreError) -> FakeStore {
        FakeStore {
            fail_with: Some(error),
            ..FakeStore::default()
        }
    }

    /// A store whose every `check` fails with `error`, such as an image that does not check out.
    pub fn check_failing(error: StoreError) -> FakeStore {
        FakeStore {
            check_fails_with: Some(error),
            ..FakeStore::default()
        }
    }

    /// A store whose every `check_folder` fails with `error`, such as a folder that ignores case.
    pub fn folder_failing(error: StoreError) -> FakeStore {
        FakeStore {
            folder_fails_with: Some(error),
            ..FakeStore::default()
        }
    }

    /// A store whose every `write_tree` fails with `error`, such as a folder that cannot hold a pack.
    pub fn tree_failing(error: StoreError) -> FakeStore {
        FakeStore {
            tree_fails_with: Some(error),
            ..FakeStore::default()
        }
    }

    /// Marks the pack of `digest` as an image in an older format: `check` and `write_tree` give
    /// `Outdated` until it is removed or kept again (ADR f4mr).
    pub fn outdate(&self, digest: Digest) {
        self.outdated.borrow_mut().insert(digest);
    }

    /// How many times `check` was called.
    pub fn checks(&self) -> usize {
        *self.checks.borrow()
    }

    /// How many packs it holds.
    pub fn len(&self) -> usize {
        self.kept.borrow().len()
    }

    /// Whether it holds no pack.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A digest of a folder's files: the bytes of each path in order, in a fixed-size form. It is a
/// stand-in for carboy's digest in tests, which need only that equal folders give equal digests.
pub fn fake_digest(files: &[(String, Vec<u8>)]) -> Digest {
    let mut digest = [0u8; 32];
    for (i, (name, bytes)) in files.iter().enumerate() {
        for (j, b) in name.bytes().chain(bytes.iter().copied()).enumerate() {
            digest[(i + j) % 32] = digest[(i + j) % 32]
                .wrapping_mul(31)
                .wrapping_add(b)
                .wrapping_add(1);
        }
    }
    digest
}

fn read_folder(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            read_folder(root, &path, out)?;
        } else {
            // Named with `/` on every system, as a pack's paths are, so a digest is the same on each.
            let name = path.strip_prefix(root).unwrap_or(&path);
            let name: Vec<_> = name.iter().map(|part| part.to_string_lossy()).collect();
            out.push((name.join("/"), std::fs::read(&path)?));
        }
    }
    Ok(())
}

impl Store for FakeStore {
    fn keep(&self, folder: &Path) -> Result<Digest, StoreError> {
        if let Some(error) = &self.fail_with {
            return Err(error.clone());
        }
        let mut files = Vec::new();
        read_folder(folder, folder, &mut files).map_err(|e| StoreError::Io {
            detail: e.to_string(),
        })?;
        let digest = fake_digest(&files);
        let mut keeps = self.keeps.borrow_mut();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(*keeps);
        *keeps += 1;
        // The same files kept again are the pack already there, kept when it was first, unless
        // its image is outdated, which the new one replaces.
        if self.outdated.borrow_mut().remove(&digest) {
            self.kept.borrow_mut().insert(digest, (files, at));
        } else {
            self.kept.borrow_mut().entry(digest).or_insert((files, at));
        }
        Ok(digest)
    }

    /// Each pack with the bytes of its files, kept at the epoch plus one second per pack kept
    /// before it, so the order of keeping is the order of the times.
    fn list(&self) -> Result<Vec<Kept>, StoreError> {
        Ok(self
            .kept
            .borrow()
            .iter()
            .map(|(digest, (files, at))| Kept {
                digest: *digest,
                bytes: files.iter().map(|(_, bytes)| bytes.len() as u64).sum(),
                kept: *at,
            })
            .collect())
    }

    fn remove(&self, digest: &Digest) -> Result<u64, StoreError> {
        self.outdated.borrow_mut().remove(digest);
        let (files, _) = self
            .kept
            .borrow_mut()
            .remove(digest)
            .ok_or(StoreError::NotFound)?;
        Ok(files.iter().map(|(_, bytes)| bytes.len() as u64).sum())
    }

    fn check(&self, digest: &Digest) -> Result<(), StoreError> {
        *self.checks.borrow_mut() += 1;
        if let Some(error) = &self.check_fails_with {
            return Err(error.clone());
        }
        if self.outdated.borrow().contains(digest) {
            return Err(StoreError::Outdated);
        }
        if self.kept.borrow().contains_key(digest) {
            Ok(())
        } else {
            Err(StoreError::NotFound)
        }
    }

    fn check_folder(&self, _folder: &Path) -> Result<(), StoreError> {
        match &self.folder_fails_with {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// Writes the files it kept for `digest` into `into`, which must not be there. It keeps no
    /// modes and no symlinks, so it writes none.
    fn write_tree(&self, digest: &Digest, into: &Path) -> Result<(), StoreError> {
        if let Some(error) = &self.tree_fails_with {
            return Err(error.clone());
        }
        if self.outdated.borrow().contains(digest) {
            return Err(StoreError::Outdated);
        }
        let kept = self.kept.borrow();
        let (files, _) = kept.get(digest).ok_or(StoreError::NotFound)?;
        if into.symlink_metadata().is_ok() {
            return Err(StoreError::FolderExists);
        }
        let io = |e: std::io::Error| StoreError::Io {
            detail: e.to_string(),
        };
        std::fs::create_dir(into).map_err(io)?;
        for (name, bytes) in files {
            let path = into.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io)?;
            }
            std::fs::write(&path, bytes).map_err(io)?;
        }
        Ok(())
    }
}

/// A host that has the folders the test gives it, each with the digest the test says, and records
/// each question it was asked.
#[derive(Debug, Default)]
pub struct FakeHost {
    folders: Vec<(Kind, String, String, HostFolder)>,
    asked: RefCell<usize>,
}

impl FakeHost {
    /// A host with no toolchains.
    pub fn new() -> FakeHost {
        FakeHost::default()
    }

    /// The host with `version` of `kind` for `arch` in `folder`, whose tree has `digest`.
    pub fn with(
        mut self,
        kind: Kind,
        version: &str,
        arch: &str,
        folder: &Path,
        digest: Digest,
    ) -> FakeHost {
        self.folders.push((
            kind,
            version.to_string(),
            arch.to_string(),
            HostFolder {
                folder: folder.to_path_buf(),
                digest,
            },
        ));
        self
    }

    /// How many times it was asked.
    pub fn asked(&self) -> usize {
        *self.asked.borrow()
    }
}

impl Host for FakeHost {
    fn find(&self, kind: Kind, version: &str, arch: &str) -> Option<HostFolder> {
        *self.asked.borrow_mut() += 1;
        self.folders
            .iter()
            .find(|(k, v, a, _)| *k == kind && v == version && a == arch)
            .map(|(_, _, _, found)| found.clone())
    }
}

/// A folder under the system's temporary folder for one contract run, not made yet: `name`, this
/// process's id and a count, so two runs never share one.
fn temp_path(name: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "poet-packs-contract-{name}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// The contract every [`Store`] passes (ADR f4mr), on folders it makes under the system's
/// temporary folder and removes after.
///
/// - Keeping a folder gives a digest that checks out, and keeping the same files again gives the
///   same digest.
/// - A digest it does not hold is `NotFound`, for `check` and for `write_tree`, and `write_tree`
///   then makes nothing.
/// - `write_tree` writes the files kept, with their bytes, into a folder that was not there.
/// - `write_tree` into a folder that is there is `FolderExists`, and leaves that folder as it was.
/// - A kept pack is listed with the bytes it takes, and removing it frees those bytes; it is then
///   neither listed nor found, and removing it again is `NotFound`.
/// - Removing a pack leaves a pack with files in common whole: it checks out and its tree is
///   written.
///
/// Panics with the clause that fails.
pub fn store_contract(store: &dyn Store) {
    let files = [("bin/tool", b"tool".as_slice()), ("lib/a/b.txt", b"b")];
    let source = temp_path("source");
    for (name, bytes) in files {
        let path = source.join(name);
        std::fs::create_dir_all(path.parent().expect("joined file path has a parent"))
            .expect("a source folder");
        std::fs::write(path, bytes).expect("a source file");
    }
    let digest = store.keep(&source).expect("keeps a folder");
    assert_eq!(store.check(&digest), Ok(()), "a kept pack checks out");
    assert_eq!(
        store.keep(&source),
        Ok(digest),
        "the same files give the same digest"
    );
    let _ = std::fs::remove_dir_all(&source);

    let missing = [0xa5; 32];
    let nowhere = temp_path("nowhere");
    assert_eq!(store.check(&missing), Err(StoreError::NotFound));
    assert_eq!(
        store.write_tree(&missing, &nowhere),
        Err(StoreError::NotFound),
        "a pack it does not hold is not found"
    );
    assert!(nowhere.symlink_metadata().is_err(), "and nothing is made");

    let into = temp_path("tree");
    store.write_tree(&digest, &into).expect("writes the tree");
    for (name, bytes) in files {
        assert_eq!(
            std::fs::read(into.join(name)).expect("a written file"),
            bytes,
            "{name} holds its bytes"
        );
    }
    assert_eq!(
        store.write_tree(&digest, &into),
        Err(StoreError::FolderExists),
        "a folder that is there is refused"
    );
    assert_eq!(
        std::fs::read(into.join("bin/tool")).expect("still there"),
        b"tool",
        "and left as it was"
    );
    let _ = std::fs::remove_dir_all(&into);

    let listed = |d: &Digest| {
        store
            .list()
            .expect("lists")
            .into_iter()
            .find(|k| k.digest == *d)
    };
    let first = listed(&digest).expect("a kept pack is listed");
    assert!(first.bytes > 0, "with the bytes it takes");
    let other_files = [("bin/tool", b"tool".as_slice()), ("lib/c.txt", b"c")];
    let other_source = temp_path("other");
    for (name, bytes) in other_files {
        let path = other_source.join(name);
        std::fs::create_dir_all(path.parent().expect("joined file path has a parent"))
            .expect("a source folder");
        std::fs::write(path, bytes).expect("a source file");
    }
    let other = store.keep(&other_source).expect("keeps a second folder");
    let _ = std::fs::remove_dir_all(&other_source);
    assert_eq!(
        store.remove(&digest),
        Ok(first.bytes),
        "removing a pack frees the bytes it was listed with"
    );
    assert_eq!(store.check(&digest), Err(StoreError::NotFound));
    assert!(listed(&digest).is_none(), "and it is no longer listed");
    assert_eq!(
        store.remove(&digest),
        Err(StoreError::NotFound),
        "a pack removed is not found"
    );
    assert_eq!(
        store.check(&other),
        Ok(()),
        "a pack with files in common still checks out"
    );
    let other_into = temp_path("other-tree");
    store
        .write_tree(&other, &other_into)
        .expect("and its tree is written");
    assert_eq!(
        std::fs::read(other_into.join("bin/tool")).expect("a shared file"),
        b"tool"
    );
    let _ = std::fs::remove_dir_all(&other_into);
    store.remove(&other).expect("removes the second pack");
}

/// The versions no installer may plan: a channel, a range, a partial version, an injected string.
pub const NOT_VERSIONS: [&str; 5] = ["stable", "1.100", "^1.100.1", "1.100.1; rm -rf /", ""];

/// The contract every [`crate::core::Installer`] passes (ADR n5rb), given a `version` it plans.
///
/// - It plans `version` for `aarch64` and `x86_64`, for its own kind, with the version and the
///   architecture it was asked for.
/// - The plan names at least one host, each a bare host name: no scheme, path, port or space.
/// - The plan has a program, and no argument holds the version inside other text, so the version
///   is never spliced into a script.
/// - A channel, a range or an injected string is `BadVersion`; another architecture is
///   `UnsupportedArch`.
/// - [`crate::core::install_pack`] runs the plan it gives, once, and keeps what the world wrote.
///
/// Panics with the clause that fails.
pub fn installer_contract(installer: &dyn crate::core::Installer, version: &str) {
    use crate::core::{install_pack, PlanError};
    for arch in ["aarch64", "x86_64"] {
        let plan = installer
            .plan(version, arch)
            .unwrap_or_else(|e| panic!("plans {version} for {arch}: {e:?}"));
        assert_eq!(plan.kind, installer.kind(), "the plan is for its own kind");
        assert_eq!(plan.version, version, "the plan is for the version asked");
        assert_eq!(plan.arch, arch, "the plan is for the architecture asked");
        assert!(!plan.hosts.is_empty(), "the plan names a host");
        for host in &plan.hosts {
            assert!(
                !host.is_empty()
                    && host.bytes().all(|b| b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || b"-.".contains(&b)),
                "{host:?} is a bare host name"
            );
        }
        assert!(!plan.program.is_empty(), "the plan has a program");
        for argument in &plan.program {
            assert!(
                argument == version || !argument.contains(version),
                "the version is an argument of its own, never inside {argument:?}"
            );
        }
    }
    for text in NOT_VERSIONS {
        assert_eq!(
            installer.plan(text, "aarch64"),
            Err(PlanError::BadVersion),
            "{text:?} is no version"
        );
    }
    assert_eq!(
        installer.plan(version, "riscv64"),
        Err(PlanError::UnsupportedArch),
        "an architecture with no build is refused"
    );
    let files = vec![("bin/tool".to_string(), b"tool".to_vec())];
    let world = FakeWorld::new(Behaviour::Writes(files.clone()));
    let store = FakeStore::new();
    let scratch = std::env::temp_dir().join(format!(
        "poet-packs-contract-{}-{}",
        std::process::id(),
        installer.kind().name()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("a scratch folder");
    let pack = install_pack(installer, &world, &store, version, "aarch64", &scratch)
        .expect("install_pack runs the plan");
    let _ = std::fs::remove_dir_all(&scratch);
    assert_eq!(
        world.plans(),
        vec![installer.plan(version, "aarch64").unwrap()],
        "the world ran the plan once"
    );
    assert_eq!(
        pack.digest,
        fake_digest(&files),
        "the store kept what the world wrote"
    );
}

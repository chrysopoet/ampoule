//! The lock and `ensure` with fakes (ADR f4mr): the lock's text round-trips and anything else is
//! refused by identity; a pack comes from the store, then the host, then the install world.

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::testkit as potion_testkit;
use potion::{
    check, ensure, EnsureError, Ensured, Field, InstallError, Installer, Kind, Lock, LockError,
    LockedPack, NoHost, Pack, Plan, PlanError, Store, StoreError, MAX_LOCK_BYTES,
};
use potion_testkit::{fake_digest, Behaviour, FakeHost, FakeStore, FakeWorld};
use proptest::prelude::*;

struct FixedInstaller(Kind);

impl Installer for FixedInstaller {
    fn kind(&self) -> Kind {
        self.0
    }
    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        Ok(Plan {
            kind: self.0,
            version: version.to_string(),
            arch: arch.to_string(),
            program: vec!["fixed".to_string()],
            hosts: vec!["example.org".to_string()],
        })
    }
}

fn files() -> Vec<(String, Vec<u8>)> {
    vec![("bin/rustc".to_string(), b"rustc".to_vec())]
}

fn locked(digest: [u8; 32]) -> LockedPack {
    LockedPack {
        kind: Kind::Rust,
        version: "1.100.1".to_string(),
        arch: "aarch64".to_string(),
        digest,
    }
}

const GOOD: &str = "lock = 1\n\n[[pack]]\nkind = \"rust\"\nversion = \"1.100.1\"\narch = \"aarch64\"\ndigest = \"b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7\"\n";

#[test]
fn a_lock_reads_back_as_the_lock_it_was() {
    let lock = Lock::parse(GOOD.as_bytes()).expect("a lock in its form is read");
    assert_eq!(lock.packs().len(), 1);
    assert_eq!(lock.packs()[0].kind, Kind::Rust);
    assert_eq!(Lock::parse(lock.render().as_bytes()), Ok(lock.clone()));
    assert!(lock.find(Kind::Rust, "aarch64").is_some());
    assert!(lock.find(Kind::Rust, "x86_64").is_none());
}

#[test]
fn a_lock_of_packs_is_ordered_and_refuses_two_of_one_kind_and_arch() {
    let pack = |kind, arch: &str, d| Pack {
        plan: FixedInstaller(kind).plan("1.2.3", arch).unwrap(),
        digest: [d; 32],
    };
    let lock = Lock::of(&[pack(Kind::Go, "aarch64", 1), pack(Kind::Rust, "aarch64", 2)]).unwrap();
    let kinds: Vec<_> = lock.packs().iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [Kind::Rust, Kind::Go], "ordered by kind");
    assert_eq!(
        Lock::of(&[
            pack(Kind::Rust, "aarch64", 1),
            pack(Kind::Rust, "aarch64", 2)
        ]),
        Err(LockError::Duplicate { index: 1 })
    );
    assert_eq!(
        Lock::parse(Lock::new().render().as_bytes()),
        Ok(Lock::new())
    );
}

#[test]
fn anything_not_in_the_locks_form_is_refused_by_identity() {
    let with = |from: &str, to: &str| GOOD.replace(from, to);
    let cases: Vec<(String, LockError)> = vec![
        ("lock = [".to_string(), LockError::NotToml),
        (with("lock = 1", "lock = 2"), LockError::Format),
        (with("lock = 1\n", ""), LockError::Format),
        (format!("extra = 1\n{GOOD}"), LockError::UnknownKey),
        ("lock = 1\npack = 3\n".to_string(), LockError::UnknownKey),
        (
            with("kind = \"rust\"\n", ""),
            LockError::Missing {
                index: 0,
                field: Field::Kind,
            },
        ),
        (
            with("kind = \"rust\"", "kind = \"cobol\""),
            LockError::Bad {
                index: 0,
                field: Field::Kind,
            },
        ),
        (
            with("kind = \"rust\"", "kind = 3"),
            LockError::Bad {
                index: 0,
                field: Field::Kind,
            },
        ),
        (
            with("1.100.1", "v1.100.1"),
            LockError::Bad {
                index: 0,
                field: Field::Version,
            },
        ),
        (
            with("1.100.1", "stable"),
            LockError::Bad {
                index: 0,
                field: Field::Version,
            },
        ),
        (
            with("\"aarch64\"", "\"arm 64\""),
            LockError::Bad {
                index: 0,
                field: Field::Arch,
            },
        ),
        (
            with("\"aarch64\"", "\"../x\""),
            LockError::Bad {
                index: 0,
                field: Field::Arch,
            },
        ),
        (
            with("b1bc", "B1BC"),
            LockError::Bad {
                index: 0,
                field: Field::Digest,
            },
        ),
        (
            with("b1bc", "b1b"),
            LockError::Bad {
                index: 0,
                field: Field::Digest,
            },
        ),
        (
            with("arch =", "url = \"x\"\narch ="),
            LockError::UnknownField { index: 0 },
        ),
        (
            format!("{GOOD}{}", &GOOD[9..]),
            LockError::Duplicate { index: 1 },
        ),
    ];
    for (text, error) in cases {
        assert_eq!(Lock::parse(text.as_bytes()), Err(error), "{text}");
    }
    assert_eq!(Lock::parse(&[0xff, 0xfe]), Err(LockError::NotToml));
    let big = format!("{GOOD}#{}", "x".repeat(MAX_LOCK_BYTES));
    assert_eq!(Lock::parse(big.as_bytes()), Err(LockError::TooLarge));
}

fn keep(store: &FakeStore, name: &str) -> [u8; 32] {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(name), name).unwrap();
    store.keep(dir.path()).unwrap()
}

fn lock_of(kind: Kind, digest: [u8; 32]) -> Lock {
    Lock::of(&[Pack {
        plan: FixedInstaller(kind).plan("1.100.1", "aarch64").unwrap(),
        digest,
    }])
    .unwrap()
}

#[test]
fn unused_names_the_packs_no_lock_names_the_earliest_kept_first() {
    let store = FakeStore::new();
    let old = keep(&store, "old");
    let used = keep(&store, "used");
    let also_used = keep(&store, "also-used");
    let new = keep(&store, "new");
    let locks = [lock_of(Kind::Rust, used), lock_of(Kind::Go, also_used)];
    let unused = potion::unused(&store, &locks).unwrap();
    let digests: Vec<_> = unused.iter().map(|k| k.digest).collect();
    assert_eq!(digests, vec![old, new]);
    assert!(unused[0].kept < unused[1].kept);
    assert_eq!(store.len(), 4, "it removes nothing itself");
    for k in &unused {
        assert_eq!(store.remove(&k.digest), Ok(k.bytes));
    }
    assert_eq!(check(&locks[0], &store), vec![Ok(())]);
    assert_eq!(check(&locks[1], &store), vec![Ok(())]);
    assert_eq!(potion::unused(&store, &locks), Ok(vec![]));
}

#[test]
fn with_no_lock_every_pack_is_unused_and_an_empty_store_has_none() {
    let store = FakeStore::new();
    assert_eq!(potion::unused(&store, &[]), Ok(vec![]));
    let only = keep(&store, "only");
    let unused = potion::unused(&store, &[]).unwrap();
    assert_eq!(unused.len(), 1);
    assert_eq!(unused[0].digest, only);
}

#[test]
fn check_says_which_packs_the_store_holds() {
    let store = FakeStore::new();
    let scratch = tempfile::tempdir().unwrap();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let made = potion::install_pack(
        &FixedInstaller(Kind::Rust),
        &world,
        &store,
        "1.100.1",
        "aarch64",
        scratch.path(),
    )
    .unwrap();
    let lock = Lock::of(&[
        made.clone(),
        Pack {
            plan: FixedInstaller(Kind::Go).plan("1.27.4", "aarch64").unwrap(),
            digest: [9; 32],
        },
    ])
    .unwrap();
    assert_eq!(
        check(&lock, &store),
        vec![Ok(()), Err(StoreError::NotFound)]
    );
}

#[test]
fn a_host_with_the_locked_toolchain_uses_no_store_and_no_network() {
    let folder = tempfile::tempdir().unwrap();
    let digest = fake_digest(&files());
    let host = FakeHost::new().with(Kind::Rust, "1.100.1", "aarch64", folder.path(), digest);
    let store = FakeStore::new();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let scratch = tempfile::tempdir().unwrap();
    let got = ensure(
        &locked(digest),
        &host,
        &store,
        &FixedInstaller(Kind::Rust),
        &world,
        scratch.path(),
    );
    assert_eq!(got, Ok(Ensured::Host(folder.path().to_path_buf())));
    assert!(world.plans().is_empty(), "the install world was not asked");
    assert!(store.is_empty(), "nothing was written to the store");
    assert!(std::fs::read_dir(scratch.path()).unwrap().next().is_none());
}

#[test]
fn a_host_without_it_builds_the_pack_once() {
    let digest = fake_digest(&files());
    let other = tempfile::tempdir().unwrap();
    // The host has the version, but its tree is not the locked one: it is not used.
    let host = FakeHost::new().with(Kind::Rust, "1.100.1", "aarch64", other.path(), [7; 32]);
    let store = FakeStore::new();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let first = tempfile::tempdir().unwrap();
    let pack = locked(digest);
    let installer = FixedInstaller(Kind::Rust);
    assert_eq!(
        ensure(&pack, &host, &store, &installer, &world, first.path()),
        Ok(Ensured::Installed)
    );
    let second = tempfile::tempdir().unwrap();
    assert_eq!(
        ensure(&pack, &host, &store, &installer, &world, second.path()),
        Ok(Ensured::Store)
    );
    assert_eq!(world.plans().len(), 1, "built once");
    assert_eq!(store.len(), 1);
    assert_eq!(
        host.asked(),
        1,
        "the store answered the second time, before the host"
    );
}

#[test]
fn an_image_of_an_older_format_is_built_again() {
    let digest = fake_digest(&files());
    let store = FakeStore::new();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let installer = FixedInstaller(Kind::Rust);
    let pack = locked(digest);
    let first = tempfile::tempdir().unwrap();
    ensure(&pack, &NoHost, &store, &installer, &world, first.path()).unwrap();
    store.outdate(digest);
    let second = tempfile::tempdir().unwrap();
    assert_eq!(
        ensure(&pack, &NoHost, &store, &installer, &world, second.path()),
        Ok(Ensured::Installed),
        "an outdated image is derived data, built again"
    );
    assert_eq!(store.check(&digest), Ok(()), "and the store holds it whole");
    assert_eq!(world.plans().len(), 2);
}

#[test]
fn an_image_of_a_newer_format_is_left_and_named() {
    let scratch = tempfile::tempdir().unwrap();
    let newer = FakeStore::check_failing(StoreError::Newer);
    let world = FakeWorld::new(Behaviour::Writes(files()));
    assert_eq!(
        ensure(
            &locked(fake_digest(&files())),
            &NoHost,
            &newer,
            &FixedInstaller(Kind::Rust),
            &world,
            scratch.path()
        ),
        Err(EnsureError::Store(StoreError::Newer))
    );
    assert!(
        world.plans().is_empty(),
        "a newer store's image is not replaced"
    );
}

#[test]
fn an_install_of_another_digest_is_refused_and_named() {
    let store = FakeStore::new();
    let world = FakeWorld::new(Behaviour::Writes(files()));
    let scratch = tempfile::tempdir().unwrap();
    let got = ensure(
        &locked([1; 32]),
        &NoHost,
        &store,
        &FixedInstaller(Kind::Rust),
        &world,
        scratch.path(),
    );
    assert_eq!(
        got,
        Err(EnsureError::DigestDiffers {
            got: fake_digest(&files())
        })
    );
}

#[test]
fn each_failure_reaches_the_caller_by_identity() {
    let scratch = tempfile::tempdir().unwrap();
    let pack = locked([1; 32]);
    let rust = FixedInstaller(Kind::Rust);
    let corrupt = FakeStore::check_failing(StoreError::Corrupt);
    let world = FakeWorld::new(Behaviour::Writes(files()));
    assert_eq!(
        ensure(&pack, &NoHost, &corrupt, &rust, &world, scratch.path()),
        Err(EnsureError::Store(StoreError::Corrupt))
    );
    assert!(
        world.plans().is_empty(),
        "an image that does not check out is not installed over"
    );

    let store = FakeStore::new();
    assert_eq!(
        ensure(
            &pack,
            &NoHost,
            &store,
            &FixedInstaller(Kind::Go),
            &world,
            scratch.path()
        ),
        Err(EnsureError::KindDiffers)
    );
    let refuses = FakeWorld::new(Behaviour::Refuses);
    assert_eq!(
        ensure(&pack, &NoHost, &store, &rust, &refuses, scratch.path()),
        Err(EnsureError::Install(InstallError::Refused))
    );
    let full = FakeStore::failing(StoreError::DiskFull);
    assert_eq!(
        ensure(&pack, &NoHost, &full, &rust, &world, scratch.path()),
        Err(EnsureError::Store(StoreError::DiskFull))
    );
}

proptest! {
    /// Any bytes give a lock or a refusal, never a panic.
    #[test]
    fn any_bytes_give_a_lock_or_a_refusal(bytes in proptest::collection::vec(any::<u8>(), 0..1024)) {
        let _ = Lock::parse(&bytes);
    }

    /// Mutated locks, which reach the field checks, never panic either.
    #[test]
    fn a_mutated_lock_never_panics(at in 0usize..GOOD.len(), text in ".{0,16}") {
        let mut lock = GOOD.as_bytes()[..at].to_vec();
        lock.extend_from_slice(text.as_bytes());
        lock.extend_from_slice(&GOOD.as_bytes()[at..]);
        let _ = Lock::parse(&lock);
    }

    /// Every lock that can be made renders to text that reads back as itself.
    #[test]
    fn every_lock_round_trips(entries in proptest::collection::vec((0usize..Kind::ALL.len(), "[a-z0-9_]{1,12}", 0u32..200, 0u32..200, any::<[u8; 32]>()), 0..6)) {
        let mut packs = Vec::new();
        for (kind, arch, minor, patch, digest) in entries {
            let kind = Kind::ALL[kind];
            if packs.iter().any(|p: &Pack| p.plan.kind == kind && p.plan.arch == arch) { continue; }
            packs.push(Pack { plan: FixedInstaller(kind).plan(&format!("1.{minor}.{patch}"), &arch).unwrap(), digest });
        }
        let lock = Lock::of(&packs).unwrap();
        prop_assert_eq!(Lock::parse(lock.render().as_bytes()), Ok(lock));
    }
}

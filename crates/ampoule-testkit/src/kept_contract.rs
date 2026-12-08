//! The contract of the [`KeptCopies`] port and of a kept copy (ADR 0053): the cases every adapter
//! passes. An adapter describes how to make a cloner that keeps into a store, and the store, with a
//! [`Subject`]; [`crate::kept_contract!`] turns every case into a test.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{
    Change, Changeset, Cloner, Conflicts, Error, ErrorCode, KeptCopies, KeptId, Provenance,
};
use tempfile::TempDir;

/// How to make, for one adapter, the cloner and the store the cases need.
pub trait Subject {
    /// A cloner whose workspaces go under `base` and are kept in `kept`.
    fn cloner(&self, base: &Path, kept: &Path) -> Box<dyn Cloner>;
    /// The store of kept copies in `kept`.
    fn kept(&self, kept: &Path) -> Box<dyn KeptCopies>;
}

/// Writes one `#[test]` for each case of the contract, in a module `kept_contract`.
#[macro_export]
macro_rules! kept_contract {
    ($subject:expr) => {
        mod kept_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::kept_contract::Subject {
                $subject
            }

            $crate::kept_contract!(@cases
                a_kept_copy_outlives_its_value_and_is_applied_later
                a_second_session_on_a_kept_copy_is_refused_until_the_first_ends
                a_kept_copy_with_a_session_or_forks_is_not_discarded
                an_unknown_id_is_refused
                a_fork_publishes_to_its_parent_and_another_fork_takes_it_in
                a_conflict_is_never_written_over_and_a_revert_settles_it
                two_forks_over_many_rounds_never_lose_a_write
            );
        }
    };
    (@cases $($case:ident)+) => {
        $(
            #[test]
            fn $case() {
                $crate::kept_contract::$case(&subject());
            }
        )+
    };
}

struct Scratch {
    _dir: TempDir,
    source: PathBuf,
    cloner: Box<dyn Cloner>,
    kept: Box<dyn KeptCopies>,
}

fn scratch(subject: &dyn Subject) -> Scratch {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("README.md"), "hello").unwrap();
    let cloner = subject.cloner(&dir.path().join("copies"), &dir.path().join("kept"));
    let kept = subject.kept(&dir.path().join("kept"));
    Scratch {
        _dir: dir,
        source,
        cloner,
        kept,
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn read(root: &Path, path: &str) -> Option<String> {
    fs::read_to_string(root.join(path)).ok()
}

/// A kept copy of `scratch.source`, its id.
fn keep(scratch: &Scratch) -> KeptId {
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    workspace.keep().unwrap()
}

fn by(command: usize) -> Provenance {
    Provenance {
        session: "test".into(),
        command,
    }
}

/// A copy kept and dropped is listed with its source, and opened again from the store its changes
/// are there to apply (ADR 0053).
pub fn a_kept_copy_outlives_its_value_and_is_applied_later(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    write(workspace.root(), "made.txt", "kept");
    let id = workspace.keep().unwrap();
    assert_eq!(
        workspace.keep().unwrap(),
        id,
        "keeping again gives the same id"
    );
    drop(workspace);
    let listed = scratch.kept.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].source, scratch.source);
    assert_eq!(listed[0].parent, None);
    let mut again = scratch.kept.open(&id).unwrap();
    let pending = again.list().unwrap();
    assert_eq!(pending.changeset.added, [Change::file("made.txt")]);
    again.apply(&pending).unwrap();
    assert_eq!(read(&scratch.source, "made.txt").as_deref(), Some("kept"));
    drop(again);
    assert!(scratch
        .kept
        .open(&id)
        .unwrap()
        .list()
        .unwrap()
        .changeset
        .is_empty());
}

/// One sandbox session at a time holds a kept copy's lease; a second is refused with
/// `kept_copy_busy` until the first lets go. Opening without a session is not refused.
pub fn a_second_session_on_a_kept_copy_is_refused_until_the_first_ends(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = keep(&scratch);
    let first = scratch.kept.open_for_session(&id).unwrap();
    match scratch.kept.open_for_session(&id) {
        Err(error) => assert_eq!(error.code(), ErrorCode::KeptCopyBusy),
        Ok(_) => panic!("a second session was let in"),
    }
    assert!(scratch.kept.open(&id).is_ok());
    drop(first);
    assert!(scratch.kept.open_for_session(&id).is_ok());
}

/// A kept copy that a session holds, or that has forks, is not discarded; once free it is, and is
/// gone from the list.
pub fn a_kept_copy_with_a_session_or_forks_is_not_discarded(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = keep(&scratch);
    let session = scratch.kept.open_for_session(&id).unwrap();
    assert_eq!(
        scratch.kept.discard(&id).map_err(|e| e.code()).err(),
        Some(ErrorCode::KeptCopyBusy)
    );
    drop(session);
    let fork = scratch.kept.fork(&id).unwrap();
    assert_eq!(
        scratch.kept.discard(&id).map_err(|e| e.code()).err(),
        Some(ErrorCode::KeptCopyBusy)
    );
    let parent = scratch.kept.list().unwrap();
    let parent = parent.iter().find(|info| info.id == id).unwrap();
    assert_eq!(parent.forks, std::slice::from_ref(&fork));
    scratch.kept.discard(&fork).unwrap();
    scratch.kept.discard(&id).unwrap();
    assert!(scratch.kept.list().unwrap().is_empty());
    assert_eq!(read(&scratch.source, "README.md").as_deref(), Some("hello"));
}

/// An id no kept copy has is refused with `kept_copy_unknown`, by every operation.
pub fn an_unknown_id_is_refused(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = KeptId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let code = |result: Result<(), Error>| result.err().map(|e| e.code());
    let unknown = Some(ErrorCode::KeptCopyUnknown);
    assert_eq!(code(scratch.kept.open(&id).map(|_| ())), unknown);
    assert_eq!(
        code(scratch.kept.open_for_session(&id).map(|_| ())),
        unknown
    );
    assert_eq!(code(scratch.kept.fork(&id).map(|_| ())), unknown);
    assert_eq!(code(scratch.kept.discard(&id)), unknown);
}

/// A fork's publish writes its changes to its parent's copy, which then lists them against the
/// caller's folder; another fork's refresh takes them in.
pub fn a_fork_publishes_to_its_parent_and_another_fork_takes_it_in(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let parent = keep(&scratch);
    let a = scratch.kept.fork(&parent).unwrap();
    let b = scratch.kept.fork(&parent).unwrap();
    let mut a_copy = scratch.kept.open(&a).unwrap();
    write(a_copy.root(), "docs/a.md", "from a");
    let published = a_copy.publish(&by(0)).unwrap();
    assert!(published.conflicts.is_empty());
    assert_eq!(
        published.published.added,
        [Change::directory("docs"), Change::file("docs/a.md")]
    );
    let parent_copy = scratch.kept.open(&parent).unwrap();
    assert_eq!(
        read(parent_copy.root(), "docs/a.md").as_deref(),
        Some("from a")
    );
    assert_eq!(
        parent_copy.list().unwrap().changeset.added,
        [Change::directory("docs"), Change::file("docs/a.md")]
    );
    assert_eq!(
        read(&scratch.source, "docs/a.md"),
        None,
        "nothing reaches the caller"
    );
    let mut b_copy = scratch.kept.open(&b).unwrap();
    let refreshed = b_copy.refresh().unwrap();
    assert!(refreshed.conflicts.is_empty());
    assert_eq!(read(b_copy.root(), "docs/a.md").as_deref(), Some("from a"));
    assert!(
        b_copy.list().unwrap().changeset.is_empty(),
        "taken in, not b's change"
    );
}

/// When another fork published a path this fork also changed, its publish is refused whole, names
/// the path, and writes nothing; its work stays. A revert takes the parent's version, and the next
/// publish carries the rest.
pub fn a_conflict_is_never_written_over_and_a_revert_settles_it(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let parent = keep(&scratch);
    let a = scratch.kept.fork(&parent).unwrap();
    let b = scratch.kept.fork(&parent).unwrap();
    let (mut a_copy, mut b_copy) = (
        scratch.kept.open(&a).unwrap(),
        scratch.kept.open(&b).unwrap(),
    );
    write(a_copy.root(), "README.md", "a's");
    write(b_copy.root(), "README.md", "b's");
    write(b_copy.root(), "other.txt", "b's other");
    assert!(a_copy.publish(&by(0)).unwrap().conflicts.is_empty());
    let refused = b_copy.publish(&by(0)).unwrap();
    assert_eq!(refused.conflicts, [PathBuf::from("README.md")]);
    assert!(refused.published.is_empty());
    let parent_root = scratch.kept.open(&parent).unwrap().root().to_path_buf();
    assert_eq!(read(&parent_root, "README.md").as_deref(), Some("a's"));
    assert_eq!(
        read(&parent_root, "other.txt"),
        None,
        "the whole publish was refused"
    );
    assert_eq!(read(b_copy.root(), "README.md").as_deref(), Some("b's"));
    b_copy
        .revert(
            &Changeset {
                changed: vec![Change::file("README.md")],
                ..Changeset::default()
            },
            Conflicts::Take,
        )
        .unwrap();
    assert_eq!(read(b_copy.root(), "README.md").as_deref(), Some("a's"));
    let published = b_copy.publish(&by(1)).unwrap();
    assert!(published.conflicts.is_empty());
    assert_eq!(published.published.added, [Change::file("other.txt")]);
    assert_eq!(
        read(&parent_root, "other.txt").as_deref(),
        Some("b's other")
    );
}

/// A small generator that gives the same numbers on every run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % limit
    }
}

/// Two forks write the same and different files over many rounds, each refreshing before and
/// publishing after, as a sandbox session with sync does. A model says, for each publish, whether
/// it may write: only if, for every path it changed, it has seen the parent's version. The store
/// must agree, so no write of one fork is ever lost to the other (ADR 0053).
pub fn two_forks_over_many_rounds_never_lose_a_write(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let parent = keep(&scratch);
    let ids = [
        scratch.kept.fork(&parent).unwrap(),
        scratch.kept.fork(&parent).unwrap(),
    ];
    let mut copies: Vec<_> = ids
        .iter()
        .map(|id| scratch.kept.open(id).unwrap())
        .collect();
    let parent_root = scratch.kept.open(&parent).unwrap().root().to_path_buf();
    let mut numbers = Numbers(53);
    // The model: each path's version in the parent, and the version each fork last took or wrote.
    let mut parent_version: BTreeMap<String, u64> = BTreeMap::new();
    let mut seen: [BTreeMap<String, u64>; 2] = [BTreeMap::new(), BTreeMap::new()];
    let mut pending: [Vec<String>; 2] = [vec![], vec![]];
    let mut next = 1u64;
    let (mut published_count, mut conflict_count) = (0, 0);
    for round in 0..60 {
        // Both forks take in what the parent has and run a command that writes a file, before either
        // publishes: what another fork publishes while a command runs is what a conflict is.
        for fork in 0..2 {
            let refreshed = copies[fork].refresh().unwrap();
            for change in refreshed.taken.paths() {
                let name = change.to_string_lossy().into_owned();
                if let Some(version) = parent_version.get(&name) {
                    seen[fork].insert(name, *version);
                }
            }
            let name = format!("f{}.txt", numbers.below(4));
            write(copies[fork].root(), &name, &format!("{next}"));
            next += 1;
            if !pending[fork].contains(&name) {
                pending[fork].push(name);
            }
        }
        let first = numbers.below(2) as usize;
        for fork in [first, 1 - first] {
            let may = pending[fork].iter().all(|path| {
                parent_version
                    .get(path)
                    .is_none_or(|v| seen[fork].get(path) == Some(v))
            });
            let copy = &mut copies[fork];
            let published = copy.publish(&by(round)).unwrap();
            assert_eq!(
                published.conflicts.is_empty(),
                may,
                "round {round}: {published:?}"
            );
            if may {
                published_count += 1;
                for path in pending[fork].drain(..) {
                    let text = read(copy.root(), &path).unwrap();
                    assert_eq!(read(&parent_root, &path).as_deref(), Some(text.as_str()));
                    let v: u64 = text.parse().unwrap();
                    parent_version.insert(path.clone(), v);
                    seen[fork].insert(path, v);
                }
            } else {
                conflict_count += 1;
                // Settle as an agent would: take the parent's version of each conflict, and go on.
                let conflicts = published.conflicts.clone();
                copy.revert(
                    &Changeset {
                        changed: conflicts
                            .iter()
                            .map(|path| Change::file(path.clone()))
                            .collect(),
                        added: conflicts
                            .iter()
                            .map(|path| Change::file(path.clone()))
                            .collect(),
                        ..Changeset::default()
                    },
                    Conflicts::Take,
                )
                .unwrap();
                for path in &conflicts {
                    let name = path.to_string_lossy().into_owned();
                    pending[fork].retain(|p| p != &name);
                    if let Some(version) = parent_version.get(&name) {
                        seen[fork].insert(name, *version);
                    }
                }
            }
            // Every version the parent holds is the one the model says.
            for (path, version) in &parent_version {
                assert_eq!(
                    read(&parent_root, path).as_deref(),
                    Some(version.to_string().as_str()),
                    "round {round}: {path}"
                );
            }
        }
    }
    assert!(
        published_count > 10 && conflict_count > 5,
        "the rounds did not exercise both: {published_count} published, {conflict_count} conflicts"
    );
}

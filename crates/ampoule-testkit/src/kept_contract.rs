//! The contract of the [`KeptCopies`] port and of a kept copy: the cases every adapter
//! passes. An adapter describes how to make a cloner that keeps into a store, and the store, with a
//! [`Subject`]; [`crate::kept_contract!`] turns every case into a test. The cases write into a copy
//! through the subject's [`Command`], as the workspace contract does.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ampoule_sandbox::{
    Change, Changeset, Cloner, Conflicts, Error, ErrorCode, KeptCopies, KeptId, Workspace,
};
use tempfile::TempDir;

use crate::command::{Command, Folder};

/// How to make, for one adapter, the cloner and the store the cases need.
pub trait Subject {
    /// A cloner whose workspaces go under `base` and are kept in `kept`.
    fn cloner(&self, base: &Path, kept: &Path) -> Box<dyn Cloner>;
    /// The store of kept copies in `kept`.
    fn kept(&self, kept: &Path) -> Box<dyn KeptCopies>;
    /// How a command in a sandbox writes into `workspace` and reads it back. By default the copy is a
    /// folder of its own, at [`Workspace::root`].
    fn command(&self, workspace: &dyn Workspace) -> Arc<dyn Command> {
        Arc::new(Folder(workspace.root().to_path_buf()))
    }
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
                a_kept_copy_held_by_a_session_is_not_deleted
                a_discard_is_refused_while_a_session_holds_the_copy
                an_unknown_id_is_refused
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

fn read(root: &Path, path: &str) -> Option<String> {
    fs::read_to_string(root.join(path)).ok()
}

/// A kept copy of `scratch.source`, its id.
fn keep(scratch: &Scratch) -> KeptId {
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    workspace.keep().unwrap()
}

/// A copy kept and dropped is listed with its source, and opened again from the store its changes
/// are there to apply.
pub fn a_kept_copy_outlives_its_value_and_is_applied_later(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    subject
        .command(&*workspace)
        .write("made.txt", "kept")
        .unwrap();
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
    let info = scratch.kept.info(&id).unwrap();
    assert_eq!(
        (info.id, info.source, info.made),
        (id.clone(), listed[0].source.clone(), listed[0].made),
        "one copy's info is its entry in the list"
    );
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

/// A kept copy that a session holds is not deleted; once free it is, and is gone from the list.
pub fn a_kept_copy_held_by_a_session_is_not_deleted(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = keep(&scratch);
    let session = scratch.kept.open_for_session(&id).unwrap();
    assert_eq!(
        scratch.kept.delete(&id).map_err(|e| e.code()).err(),
        Some(ErrorCode::KeptCopyBusy)
    );
    drop(session);
    scratch.kept.delete(&id).unwrap();
    assert!(scratch.kept.list().unwrap().is_empty());
    assert_eq!(read(&scratch.source, "README.md").as_deref(), Some("hello"));
}

/// While a sandbox session holds the copy, a discard is refused with `kept_copy_busy` from the
/// session's own handle and from a handle opened alone; listing and applying are not refused
///. Once the session ends, the discard is made.
pub fn a_discard_is_refused_while_a_session_holds_the_copy(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = keep(&scratch);
    let mut session = scratch.kept.open_for_session(&id).unwrap();
    let copy = subject.command(&*session);
    copy.write("keep.txt", "agent").unwrap();
    copy.write("drop.txt", "agent").unwrap();
    let mut alone = scratch.kept.open(&id).unwrap();
    let pending = alone.list().unwrap();
    let busy = |result: Result<_, Error>| result.err().map(|e| e.code());
    assert_eq!(
        busy(
            alone
                .discard(&pending.changeset, Conflicts::Take)
                .map(|_| ())
        ),
        Some(ErrorCode::KeptCopyBusy)
    );
    assert_eq!(
        busy(
            session
                .discard(&pending.changeset, Conflicts::Take)
                .map(|_| ())
        ),
        Some(ErrorCode::KeptCopyBusy)
    );
    let keep_only = Changeset {
        added: vec![Change::file("keep.txt")],
        ..Changeset::default()
    };
    alone.apply(&pending.only(&keep_only)).unwrap();
    assert_eq!(read(&scratch.source, "keep.txt").as_deref(), Some("agent"));
    drop(session);
    let drop_only = Changeset {
        added: vec![Change::file("drop.txt")],
        ..Changeset::default()
    };
    alone.discard(&drop_only, Conflicts::Take).unwrap();
    let copy = subject.command(&*alone);
    assert_eq!(copy.read("drop.txt"), None);
    assert_eq!(copy.read("keep.txt").as_deref(), Some("agent"));
}

/// An id no kept copy has is refused with `kept_copy_unknown`, by every operation.
pub fn an_unknown_id_is_refused(subject: &dyn Subject) {
    let scratch = scratch(subject);
    let id = KeptId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let code = |result: Result<(), Error>| result.err().map(|e| e.code());
    let unknown = Some(ErrorCode::KeptCopyUnknown);
    assert_eq!(code(scratch.kept.info(&id).map(|_| ())), unknown);
    assert_eq!(code(scratch.kept.open(&id).map(|_| ())), unknown);
    assert_eq!(
        code(scratch.kept.open_for_session(&id).map(|_| ())),
        unknown
    );
    assert_eq!(code(scratch.kept.delete(&id)), unknown);
}

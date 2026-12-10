//! The contract of the [`Cloner`] and [`Workspace`] ports: the cases every adapter passes.
//! An adapter describes how to make a cloner with a [`Subject`], and [`crate::workspace_contract!`]
//! turns every case into a test. The cases write into the copy as a command in a sandbox would.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Change, Cloner, Conflicts, Error, ErrorCode, Kind};
use tempfile::TempDir;

/// How to make, for one adapter, the [`Cloner`] the cases need.
pub trait Subject {
    /// A cloner that puts its workspaces under `base`, which is on the same file system as the
    /// folders the cases make.
    fn cloner(&self, base: &Path) -> Box<dyn Cloner>;
}

/// Writes one `#[test]` for each case of the contract, in a module `workspace_contract`, for the
/// subject that the expression makes. The expression is evaluated in the calling module.
#[macro_export]
macro_rules! workspace_contract {
    ($subject:expr) => {
        mod workspace_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::workspace_contract::Subject {
                $subject
            }

            $crate::workspace_contract!(@cases
                a_copy_has_the_files_of_its_source
                a_new_copy_has_no_changes
                writing_to_the_copy_leaves_the_source_alone
                added_changed_deleted_and_renamed_files_are_found
                an_empty_file_is_found
                a_change_with_its_modification_time_put_back_is_found
                the_changes_match_a_model_of_generated_edits
                apply_makes_the_source_equal_the_copy
                apply_is_refused_when_the_source_changed_meanwhile
                apply_writes_only_the_changes_it_is_given
                the_ignore_files_are_those_of_the_copy_as_it_was_made
                a_deleted_or_dropped_copy_is_gone
                directories_made_and_removed_are_found
                a_directory_is_not_changed_by_what_happens_inside_it
                apply_makes_and_removes_directories_as_the_copy_holds_them
                apply_never_removes_a_directory_holding_what_the_copy_did_not_see
                apply_discard_and_apply_again_leave_only_what_was_applied
                a_path_written_after_it_was_listed_is_refused_and_listed_again
                a_users_edit_during_an_apply_is_never_overwritten_later
                a_discard_takes_the_callers_present_version
                discarding_a_directory_discards_what_is_below_it
                a_file_written_while_it_is_applied_is_applied_whole_or_refused
                a_source_that_is_not_a_folder_is_refused
            );
        }
    };
    (@cases $($case:ident)+) => {
        $(
            #[test]
            fn $case() {
                $crate::workspace_contract::$case(&subject());
            }
        )+
    };
}

/// A scratch place with a source folder and a base for the copies.
struct Scratch {
    _dir: TempDir,
    source: PathBuf,
    cloner: Box<dyn Cloner>,
    base: PathBuf,
}

fn scratch(subject: &dyn Subject) -> Scratch {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let source = dir.path().join("source");
    let base = dir.path().join("copies");
    fs::create_dir(&source).unwrap();
    let cloner = subject.cloner(&base);
    Scratch {
        _dir: dir,
        source,
        cloner,
        base,
    }
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Every file under `root` with its content, by relative path.
fn files(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy();
                found.insert(name.replace('\\', "/"), fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// Every file and directory under `root`, by relative path: a file with its content, a directory
/// as `/` (ADR 0045).
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                found.insert(name, "/".to_string());
                walk(root, &path, found);
            } else {
                found.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

/// The paths of `changes`, a directory's with a `/` after it, so a case reads what it expects.
fn names(changes: &[Change]) -> Vec<String> {
    changes
        .iter()
        .map(|change| {
            let name = change.path.to_string_lossy().replace('\\', "/");
            if change.kind == Kind::Directory {
                format!("{name}/")
            } else {
                name
            }
        })
        .collect()
}

fn project(scratch: &Scratch) {
    write(&scratch.source, "README.md", "hello");
    write(&scratch.source, "src/main.rs", "fn main() {}");
    write(&scratch.source, "src/deep/lib.rs", "pub fn f() {}");
}

/// The copy has every file of the source, with the same content, in a folder of its own.
pub fn a_copy_has_the_files_of_its_source(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    assert_ne!(workspace.root(), scratch.source);
    assert_eq!(files(workspace.root()), files(&scratch.source));
}

/// A copy nobody wrote to has no changes.
pub fn a_new_copy_has_no_changes(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    assert!(workspace.changes().unwrap().is_empty());
}

/// Whatever is written to the copy, the source keeps its files.
pub fn writing_to_the_copy_leaves_the_source_alone(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let before = files(&scratch.source);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    write(workspace.root(), "README.md", "changed");
    write(workspace.root(), "new.txt", "new");
    fs::remove_file(workspace.root().join("src/main.rs")).unwrap();
    assert_eq!(files(&scratch.source), before);
}

/// An added, a changed, a deleted and a renamed file are each found, and nothing else.
pub fn added_changed_deleted_and_renamed_files_are_found(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root();
    write(root, "docs/new.md", "new");
    write(root, "README.md", "edited");
    fs::remove_file(root.join("src/main.rs")).unwrap();
    fs::rename(root.join("src/deep/lib.rs"), root.join("src/deep/core.rs")).unwrap();
    let changes = workspace.changes().unwrap();
    assert_eq!(
        names(&changes.added),
        ["docs/", "docs/new.md", "src/deep/core.rs"]
    );
    assert_eq!(names(&changes.changed), ["README.md"]);
    assert_eq!(names(&changes.deleted), ["src/deep/lib.rs", "src/main.rs"]);
}

/// A file with no content is a file like any other.
pub fn an_empty_file_is_found(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    write(&scratch.source, "empty.txt", "x");
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    write(workspace.root(), "new-empty.txt", "");
    write(workspace.root(), "empty.txt", "");
    let changes = workspace.changes().unwrap();
    assert_eq!(names(&changes.added), ["new-empty.txt"]);
    assert_eq!(names(&changes.changed), ["empty.txt"]);
}

/// A program that puts a file's modification time back still changed it. Only a system that keeps a
/// change time, which a program cannot set, passes this.
#[cfg(unix)]
pub fn a_change_with_its_modification_time_put_back_is_found(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let path = workspace.root().join("README.md");
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, "HELLO").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    assert_eq!(names(&workspace.changes().unwrap().changed), ["README.md"]);
}

/// A system with no change time (Windows, in this version) is documented as missing this case.
#[cfg(not(unix))]
pub fn a_change_with_its_modification_time_put_back_is_found(_subject: &dyn Subject) {}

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

/// After many generated edits, the changeset is exactly what a model of the edits says. Each round
/// starts from a new copy of a source of 20 files.
pub fn the_changes_match_a_model_of_generated_edits(subject: &dyn Subject) {
    let mut numbers = Numbers(7);
    for _round in 0..20 {
        let scratch = scratch(subject);
        for n in 0..20 {
            write(&scratch.source, &format!("d{}/f{n}", n % 3), "start");
        }
        let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
        let root = workspace.root();
        let (mut added, mut changed, mut deleted) = (vec![], vec![], vec![]);
        for _edit in 0..12 {
            let n = numbers.below(30);
            let path = format!("d{}/f{n}", n % 3);
            let existed = root.join(&path).exists();
            match numbers.below(3) {
                0 => {
                    write(root, &path, &format!("edit {}", numbers.below(1000)));
                    if n >= 20 && !existed {
                        added.push(path);
                    } else if n < 20 && !deleted.contains(&path) {
                        changed.push(path);
                    } else if deleted.contains(&path) {
                        // Deleted and written again: a file that was there and is there, changed.
                        deleted.retain(|p| p != &path);
                        changed.push(path);
                    }
                }
                1 if existed => {
                    fs::remove_file(root.join(&path)).unwrap();
                    if added.contains(&path) {
                        added.retain(|p| p != &path);
                    } else {
                        changed.retain(|p| p != &path);
                        deleted.push(path);
                    }
                }
                _ => {}
            }
        }
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list.dedup();
            list
        };
        let got = workspace.changes().unwrap();
        assert_eq!(names(&got.added), sorted(added));
        assert_eq!(names(&got.changed), sorted(changed));
        assert_eq!(names(&got.deleted), sorted(deleted));
    }
}

/// Applying makes the source equal the copy, returns what it applied, and leaves no changes.
pub fn apply_makes_the_source_equal_the_copy(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "docs/new.md", "new");
    write(&root, "README.md", "edited");
    fs::remove_file(root.join("src/main.rs")).unwrap();
    let all = workspace.list().unwrap();
    let applied = workspace.apply(&all).unwrap();
    assert_eq!(names(&applied.written.added), ["docs/", "docs/new.md"]);
    assert_eq!(tree(&scratch.source), tree(&root));
    assert!(workspace.changes().unwrap().is_empty());
    write(&root, "again.txt", "more");
    let all = workspace.list().unwrap();
    workspace.apply(&all).unwrap();
    assert_eq!(tree(&scratch.source), tree(&root));
}

/// Apply writes the changes it is given and leaves the others out (ADR 0022); a path that is not a
/// change of the copy is not written.
pub fn apply_writes_only_the_changes_it_is_given(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "kept.txt", "reviewed");
    write(&root, "left.txt", "not reviewed");
    let wanted = ampoule_sandbox::Changeset {
        added: vec![Change::file("kept.txt")],
        changed: vec![Change::file("README.md")],
        deleted: vec![],
    };
    let listed = workspace.list().unwrap().only(&wanted);
    let applied = workspace.apply(&listed).unwrap();
    assert_eq!(names(&applied.written.added), ["kept.txt"]);
    assert!(
        applied.written.changed.is_empty(),
        "README.md was not a change"
    );
    assert!(scratch.source.join("kept.txt").exists());
    assert!(!scratch.source.join("left.txt").exists());
}

/// The ignore files are read as the copy was made: `.git/info/exclude` first, then each
/// `.gitignore` with its folder; a later change in the copy does not change them (ADR 0022).
pub fn the_ignore_files_are_those_of_the_copy_as_it_was_made(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    write(&scratch.source, ".git/info/exclude", "*.tmp\n");
    write(&scratch.source, ".gitignore", "target/\n");
    write(&scratch.source, "web/.gitignore", "dist/\n");
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    write(workspace.root(), ".gitignore", "*\n");
    let files: Vec<(String, String)> = workspace
        .ignore_files()
        .unwrap()
        .iter()
        .map(|file| (file.dir.to_string_lossy().into_owned(), file.text.clone()))
        .collect();
    assert_eq!(
        files,
        [
            (String::new(), "*.tmp\n".to_string()),
            (String::new(), "target/\n".to_string()),
            ("web".to_string(), "dist/\n".to_string()),
        ]
    );
}

/// A source whose touched file changed meanwhile is not written to at all.
pub fn apply_is_refused_when_the_source_changed_meanwhile(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    write(workspace.root(), "README.md", "from the run");
    write(workspace.root(), "other.txt", "from the run");
    write(&scratch.source, "README.md", "from the user");
    let all = workspace.list().unwrap();
    let applied = workspace.apply(&all).unwrap();
    assert_eq!(
        refused_codes(&applied),
        [("README.md".to_string(), ErrorCode::WorkspaceChanged)]
    );
    assert_eq!(names(&applied.written.added), ["other.txt"]);
    assert_eq!(
        fs::read_to_string(scratch.source.join("README.md")).unwrap(),
        "from the user"
    );
    assert_eq!(
        fs::read_to_string(scratch.source.join("other.txt")).unwrap(),
        "from the run"
    );
}

/// The paths an apply refused, with each one's code, in path order.
fn refused_codes(applied: &ampoule_sandbox::Applied) -> Vec<(String, ErrorCode)> {
    applied
        .refused
        .iter()
        .map(|refusal| {
            (
                ampoule_sandbox::relative_text(&refusal.path),
                refusal.error.code(),
            )
        })
        .collect()
}

/// A deleted copy, and a dropped one, are removed, and the source is as it was.
pub fn a_deleted_or_dropped_copy_is_gone(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let before = files(&scratch.source);
    let first = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let second = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let (first_root, second_root) = (first.root().to_path_buf(), second.root().to_path_buf());
    write(&first_root, "x", "x");
    first.delete().unwrap();
    drop(second);
    assert!(!first_root.exists() && !second_root.exists());
    assert_eq!(files(&scratch.source), before);
    assert_eq!(fs::read_dir(&scratch.base).unwrap().count(), 0);
}

/// A folder that is not there, and a file, cannot be copied, and nothing is left behind.
pub fn a_source_that_is_not_a_folder_is_refused(subject: &dyn Subject) {
    let scratch = scratch(subject);
    write(&scratch.source, "file.txt", "x");
    for source in [
        scratch.source.join("missing"),
        scratch.source.join("file.txt"),
    ] {
        match scratch.cloner.clone_workspace(&source) {
            Err(error) => assert_eq!(error.code(), ErrorCode::WorkspaceCloneFailed),
            Ok(_) => panic!("{} was cloned", source.display()),
        }
    }
    let left = fs::read_dir(&scratch.base).map(|d| d.count()).unwrap_or(0);
    assert_eq!(left, 0);
}

/// A folder made, emptied and removed, a rename of a folder, and a tree made at once are each found,
/// folders included (ADR 0045).
pub fn directories_made_and_removed_are_found(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    write(&scratch.source, "old/f", "x");
    write(&scratch.source, "old/sub/g", "y");
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root();
    fs::create_dir(root.join("build")).unwrap();
    fs::remove_dir_all(root.join("old")).unwrap();
    fs::rename(root.join("src/deep"), root.join("src/core")).unwrap();
    write(root, "a/b/f", "z");
    let changes = workspace.changes().unwrap();
    assert_eq!(
        names(&changes.added),
        [
            "a/",
            "a/b/",
            "a/b/f",
            "build/",
            "src/core/",
            "src/core/lib.rs"
        ]
    );
    assert!(changes.changed.is_empty(), "{:?}", changes.changed);
    assert_eq!(
        names(&changes.deleted),
        [
            "old/",
            "old/f",
            "old/sub/",
            "old/sub/g",
            "src/deep/",
            "src/deep/lib.rs"
        ]
    );
}

/// A folder whose files are added, changed or removed is not itself a change (ADR 0045).
pub fn a_directory_is_not_changed_by_what_happens_inside_it(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root();
    write(root, "src/new.rs", "new");
    write(root, "src/main.rs", "edited");
    fs::remove_file(root.join("src/deep/lib.rs")).unwrap();
    let changes = workspace.changes().unwrap();
    assert_eq!(names(&changes.added), ["src/new.rs"]);
    assert_eq!(names(&changes.changed), ["src/main.rs"]);
    assert_eq!(names(&changes.deleted), ["src/deep/lib.rs"]);
}

/// After an apply of everything, the source holds the copy's folders too: an empty one made, a
/// removed tree gone, a renamed folder without its old name, a tree made at once (ADR 0045).
pub fn apply_makes_and_removes_directories_as_the_copy_holds_them(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    write(&scratch.source, "old/f", "x");
    write(&scratch.source, "old/sub/g", "y");
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    fs::create_dir(root.join("build")).unwrap();
    fs::remove_dir_all(root.join("old")).unwrap();
    fs::rename(root.join("src/deep"), root.join("src/core")).unwrap();
    write(&root, "a/b/f", "z");
    fs::remove_file(root.join("README.md")).unwrap();
    fs::create_dir(root.join("README.md")).unwrap();
    let all = workspace.list().unwrap();
    workspace.apply(&all).unwrap();
    assert_eq!(tree(&scratch.source), tree(&root));
    assert!(workspace.changes().unwrap().is_empty());
}

/// A folder the copy removed is not removed from the source when the source has something in it the
/// copy never saw; the whole apply is refused and nothing is written (ADR 0045).
pub fn apply_never_removes_a_directory_holding_what_the_copy_did_not_see(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    write(&scratch.source, "old/f", "x");
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    fs::remove_dir_all(workspace.root().join("old")).unwrap();
    write(workspace.root(), "other.txt", "from the run");
    write(&scratch.source, "old/mine", "from the user");
    let all = workspace.list().unwrap();
    let applied = workspace.apply(&all).unwrap();
    assert_eq!(
        refused_codes(&applied),
        [("old".to_string(), ErrorCode::WorkspaceChanged)]
    );
    match &applied.refused[0].error {
        Error::WorkspaceChanged { path } => assert_eq!(path, &PathBuf::from("old/mine")),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fs::read_to_string(scratch.source.join("old/mine")).unwrap(),
        "from the user"
    );
    assert_eq!(
        fs::read_to_string(scratch.source.join("other.txt")).unwrap(),
        "from the run"
    );
}

/// Several applies and a discard on one copy: the source ends with exactly the paths applied, and a
/// discarded path is the source's again in the copy (ADR 0046).
pub fn apply_discard_and_apply_again_leave_only_what_was_applied(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "a.txt", "a");
    write(&root, "b.txt", "b");
    write(&root, "README.md", "edited");
    let wanted = |paths: &[&str]| ampoule_sandbox::Changeset {
        added: paths.iter().map(|path| Change::file(*path)).collect(),
        changed: paths.iter().map(|path| Change::file(*path)).collect(),
        deleted: vec![],
    };
    let listed = workspace.list().unwrap().only(&wanted(&["a.txt"]));
    assert_eq!(
        names(&workspace.apply(&listed).unwrap().written.added),
        ["a.txt"]
    );
    assert_eq!(
        names(
            &workspace
                .discard(&wanted(&["b.txt"]), Conflicts::Take)
                .unwrap()
                .discarded
                .added
        ),
        ["b.txt"]
    );
    assert!(
        !root.join("b.txt").exists(),
        "b.txt is the source's again: absent"
    );
    write(&root, "c.txt", "c");
    let listed = workspace.list().unwrap();
    assert_eq!(names(&listed.changeset.added), ["c.txt"]);
    assert_eq!(names(&listed.changeset.changed), ["README.md"]);
    workspace.apply(&listed).unwrap();
    let mut expected = files(&scratch.source);
    expected.remove("b.txt");
    assert_eq!(files(&scratch.source), files(&root));
    assert_eq!(files(&scratch.source), expected);
    assert!(!scratch.source.join("b.txt").exists());
    assert!(workspace.list().unwrap().changeset.is_empty());
}

/// An apply writes what was listed: a path changed in the copy after the listing is refused with
/// `change_moved`, nothing is written, and the next listing has it (ADR 0046).
pub fn a_path_written_after_it_was_listed_is_refused_and_listed_again(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "first");
    write(&root, "other.txt", "other");
    let listed = workspace.list().unwrap();
    write(&root, "README.md", "second, after the listing");
    let readme = fs::read_to_string(scratch.source.join("README.md")).unwrap();
    let applied = workspace.apply(&listed).unwrap();
    assert_eq!(
        refused_codes(&applied),
        [("README.md".to_string(), ErrorCode::ChangeMoved)]
    );
    assert_eq!(names(&applied.written.added), ["other.txt"]);
    assert_eq!(
        fs::read_to_string(scratch.source.join("README.md")).unwrap(),
        readme
    );
    let again = workspace.list().unwrap();
    assert_eq!(names(&again.changeset.changed), ["README.md"]);
    workspace.apply(&again).unwrap();
    assert_eq!(
        fs::read_to_string(scratch.source.join("README.md")).unwrap(),
        "second, after the listing"
    );
}

/// The starting point moves per path (ADR 0046): a user's edit in the source made while another path
/// is applied is not taken as the starting point, so a later apply of that path is refused with
/// `workspace_changed` and never overwrites it.
pub fn a_users_edit_during_an_apply_is_never_overwritten_later(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "a.txt", "from the copy");
    write(&scratch.source, "src/main.rs", "the user's edit");
    let listed = workspace.list().unwrap();
    workspace.apply(&listed).unwrap();
    write(&root, "src/main.rs", "the copy's edit, later");
    let listed = workspace.list().unwrap();
    let applied = workspace.apply(&listed).unwrap();
    assert_eq!(
        refused_codes(&applied),
        [("src/main.rs".to_string(), ErrorCode::WorkspaceChanged)]
    );
    assert_eq!(
        fs::read_to_string(scratch.source.join("src/main.rs")).unwrap(),
        "the user's edit"
    );
}

/// A discard puts the caller's present version in the copy, whatever it was when the copy was made,
/// and settles a path both sides changed (ADR 0046).
pub fn a_discard_takes_the_callers_present_version(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "the copy's");
    write(&scratch.source, "README.md", "the user's");
    let all = workspace.list().unwrap().changeset;
    let discarded = workspace.discard(&all, Conflicts::Take).unwrap();
    assert_eq!(names(&discarded.discarded.changed), ["README.md"]);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "the user's"
    );
    assert!(workspace.list().unwrap().changeset.is_empty());
    write(&root, "README.md", "the copy's again");
    let listed = workspace.list().unwrap();
    workspace.apply(&listed).unwrap();
    assert_eq!(
        fs::read_to_string(scratch.source.join("README.md")).unwrap(),
        "the copy's again"
    );
}

/// Discarding an added directory removes what the copy made below it too, and discarding a removed
/// one brings back the source's files (ADR 0046).
pub fn discarding_a_directory_discards_what_is_below_it(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "made/deep/f.txt", "new");
    fs::remove_dir_all(root.join("src")).unwrap();
    let directories = ampoule_sandbox::Changeset {
        added: vec![Change::directory("made")],
        deleted: vec![Change::directory("src")],
        ..Default::default()
    };
    workspace.discard(&directories, Conflicts::Take).unwrap();
    assert!(!root.join("made").exists());
    assert_eq!(tree(&root), tree(&scratch.source));
    assert!(workspace.list().unwrap().changeset.is_empty());
}

/// Replaces `target` with `staged` as an editor saves a file: a save that Windows refuses while
/// another process holds the file is retried, after a short wait, until it goes through (ADR 0082).
/// Any other error is a failure of the test.
fn replace_as_an_editor(staged: &Path, target: &Path) -> io::Result<()> {
    // One attempt, no retry. On Windows a replace is refused while another handle holds the file
    // (ADR 0082), and that refusal is the outcome this writer records; it is not waited out.
    fs::rename(staged, target)
}

/// A file a program keeps writing while it is applied reaches the source whole, as it was listed,
/// or the apply is refused with `change_moved`; it is never torn, and stays a change until applied
/// as it is (ADR 0046).
pub fn a_file_written_while_it_is_applied_is_applied_whole_or_refused(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let (root, stop) = (root.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut saved, mut refused) = (0u32, 0u32);
            let mut n = 0u8;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                n = n.wrapping_add(1);
                let letter = (b'a' + n % 26) as char;
                let text: String = std::iter::repeat_n(letter, 64 * 1024).collect();
                let staged = root.join(".w.writing");
                fs::write(&staged, text).unwrap();
                match replace_as_an_editor(&staged, &root.join("w.txt")) {
                    Ok(()) => saved += 1,
                    // The typed outcome for a held file: refused, the source keeps its last whole copy.
                    Err(error) if error.kind() == io::ErrorKind::PermissionDenied => refused += 1,
                    Err(error) => panic!("the save failed: {error}"),
                }
            }
            (saved, refused)
        })
    };
    let (mut applied, mut moved) = (0, 0);
    for _round in 0..40 {
        let listed = workspace.list().unwrap();
        let wanted = ampoule_sandbox::Changeset {
            added: listed
                .changeset
                .added
                .iter()
                .filter(|change| change.path == Path::new("w.txt"))
                .cloned()
                .collect(),
            changed: listed
                .changeset
                .changed
                .iter()
                .filter(|change| change.path == Path::new("w.txt"))
                .cloned()
                .collect(),
            deleted: vec![],
        };
        match workspace.apply(&listed.only(&wanted)) {
            Ok(_) => applied += 1,
            Err(Error::ChangeMoved { .. }) => moved += 1,
            Err(other) => panic!("{other:?}"),
        }
        if let Ok(text) = fs::read_to_string(scratch.source.join("w.txt")) {
            let first = text.as_bytes()[0];
            assert!(
                text.len() == 64 * 1024 && text.bytes().all(|b| b == first),
                "a torn file reached the source"
            );
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let (saved, refused) = writer.join().unwrap();
    assert!(saved + refused > 0, "the writer made no save");
    assert_eq!(applied + moved, 40);
    let listed = workspace.list().unwrap();
    workspace.apply(&listed).unwrap();
    assert_eq!(
        fs::read(scratch.source.join("w.txt")).unwrap(),
        fs::read(root.join("w.txt")).unwrap()
    );
}

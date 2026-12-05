//! The contract of the [`Cloner`] and [`Workspace`] ports: the cases every adapter passes.
//! An adapter describes how to make a cloner with a [`Subject`], and [`crate::workspace_contract!`]
//! turns every case into a test. The cases write into the copy as a command in a sandbox would.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Cloner, Error, ErrorCode};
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
                a_discarded_or_dropped_copy_is_gone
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

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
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
    assert_eq!(names(&changes.added), ["docs/new.md", "src/deep/core.rs"]);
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
    let all = workspace.changes().unwrap();
    let applied = workspace.apply(&all).unwrap();
    assert_eq!(names(&applied.added), ["docs/new.md"]);
    assert_eq!(files(&scratch.source), files(&root));
    assert!(workspace.changes().unwrap().is_empty());
    write(&root, "again.txt", "more");
    let all = workspace.changes().unwrap();
    workspace.apply(&all).unwrap();
    assert_eq!(files(&scratch.source), files(&root));
}

/// Apply writes the changes it is given and leaves the others out (ADR 0025); a path that is not a
/// change of the copy is not written.
pub fn apply_writes_only_the_changes_it_is_given(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let mut workspace = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "kept.txt", "reviewed");
    write(&root, "left.txt", "not reviewed");
    let wanted = ampoule_sandbox::Changeset {
        added: vec!["kept.txt".into()],
        changed: vec!["README.md".into()],
        deleted: vec![],
    };
    let applied = workspace.apply(&wanted).unwrap();
    assert_eq!(names(&applied.added), ["kept.txt"]);
    assert!(applied.changed.is_empty(), "README.md was not a change");
    assert!(scratch.source.join("kept.txt").exists());
    assert!(!scratch.source.join("left.txt").exists());
}

/// The ignore files are read as the copy was made: `.git/info/exclude` first, then each
/// `.gitignore` with its folder; a later change in the copy does not change them (ADR 0025).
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
    let before = files(&scratch.source);
    let all = workspace.changes().unwrap();
    match workspace.apply(&all) {
        Err(error @ Error::WorkspaceChanged { .. }) => {
            assert_eq!(error.code(), ErrorCode::WorkspaceChanged)
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(files(&scratch.source), before);
}

/// A discarded copy, and a dropped one, are removed, and the source is as it was.
pub fn a_discarded_or_dropped_copy_is_gone(subject: &dyn Subject) {
    let scratch = scratch(subject);
    project(&scratch);
    let before = files(&scratch.source);
    let first = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let second = scratch.cloner.clone_workspace(&scratch.source).unwrap();
    let (first_root, second_root) = (first.root().to_path_buf(), second.root().to_path_buf());
    write(&first_root, "x", "x");
    first.discard().unwrap();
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

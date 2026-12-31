//! A patch and a branch of a kept copy, against real git. A project's base is its `HEAD`
//! when the copy was made; a patch applies to a clean checkout of that base, and a branch is one
//! commit on it in the project's repository.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use poet_sandbox::{Cloner, ErrorCode};
use poet_sandbox_clone::{DiskCloner, LayerCloner, Strategy};

/// Runs git in `dir` with a fixed identity, and returns its standard output.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A git repository with three files, one of them executable, committed as its base. A branch's
/// commit takes the identity git has on the machine, which a CI container does not have, so the
/// test process is given one.
fn project(dir: &Path) {
    for (name, value) in [
        ("GIT_AUTHOR_NAME", "test"),
        ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
        ("GIT_COMMITTER_NAME", "test"),
        ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
    ] {
        std::env::set_var(name, value);
    }
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    write(dir, "README.md", "one\n");
    write(dir, "run.sh", "#!/bin/sh\necho hi\n");
    fs::set_permissions(dir.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    write(dir, "gone.txt", "bye\n");
    write(dir, "dir/a.txt", "a\n");
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "base"]);
}

/// Every file, link and executable bit of a folder, without `.git`, by path.
fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if relative == ".git" {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.insert(relative, format!("link {}", target.display()));
            } else if meta.is_dir() {
                walk(root, &path, out);
            } else {
                let executable = meta.permissions().mode() & 0o100 != 0;
                let bytes = fs::read(&path).unwrap();
                out.insert(relative, format!("file exec={executable} {bytes:?}"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// A clean checkout of the project at its base, to apply a patch to.
fn checkout_of(temp: &Path, source: &Path) -> std::path::PathBuf {
    let check = temp.join("check");
    let output = Command::new("git")
        .args(["clone", "-q"])
        .arg(source)
        .arg(&check)
        .output()
        .unwrap();
    assert!(output.status.success(), "clone");
    check
}

fn cloner(temp: &Path) -> DiskCloner {
    let copies = temp.join("copies");
    fs::create_dir_all(&copies).unwrap();
    DiskCloner::with_strategy(&copies, Strategy::Clone)
}

#[test]
fn a_patch_applies_to_the_base_and_gives_the_copys_tree() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    project(&source);
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "two\n");
    fs::remove_file(root.join("gone.txt")).unwrap();
    let selected = workspace.changes().unwrap();
    write(&root, "new/sub/x.txt", "x\n");
    fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink("README.md", root.join("link")).unwrap();

    let partial = workspace.patch_only(&selected).unwrap();
    assert!(partial.contains("+two"));
    assert!(partial.contains("deleted file mode"));
    assert!(!partial.contains("new/sub"));
    let patch = workspace.patch().unwrap();
    assert!(
        !patch.contains(".git/"),
        "the copy's git state is not in the patch"
    );
    let check = checkout_of(temp.path(), &source);
    let patch_file = temp.path().join("changes.diff");
    fs::write(&patch_file, &patch).unwrap();
    git(&check, &["apply", patch_file.to_str().unwrap()]);
    assert_eq!(tree(&check), tree(&root));
}

#[test]
fn a_commit_made_in_the_copy_does_not_move_the_base() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    project(&source);
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "two\n");
    git(&root, &["commit", "-q", "-am", "made in the copy"]);

    let patch = workspace.patch().unwrap();
    assert!(patch.contains("+two"));
    let check = checkout_of(temp.path(), &source);
    let patch_file = temp.path().join("changes.diff");
    fs::write(&patch_file, &patch).unwrap();
    git(&check, &["apply", patch_file.to_str().unwrap()]);
    assert_eq!(
        fs::read_to_string(check.join("README.md")).unwrap(),
        "two\n"
    );
}

#[test]
fn a_commit_in_the_copy_exports_files_without_importing_its_git_state() {
    for layer in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("project");
        project(&source);
        let base = git(&source, &["rev-parse", "HEAD"]);
        let copies = temp.path().join("copies");
        let kept = temp.path().join("kept");
        let mut workspace = if layer {
            LayerCloner::new(&copies)
                .with_kept(&kept)
                .clone_workspace(&source)
        } else {
            cloner(temp.path())
                .with_kept(&kept)
                .clone_workspace(&source)
        }
        .unwrap();
        let root = workspace.root();
        if layer {
            // Populate only the upper's Git state. The unchanged files live in the base.
            git(
                root,
                &[
                    "clone",
                    "-q",
                    "--no-hardlinks",
                    "--no-checkout",
                    source.to_str().unwrap(),
                    ".",
                ],
            );
            git(root, &["read-tree", "HEAD"]);
        }
        git(root, &["switch", "-c", "inside"]);
        write(root, "README.md", "committed\n");
        git(root, &["add", "README.md"]);
        git(root, &["commit", "-qm", "inside the copy"]);
        let internal = git(root, &["rev-parse", "HEAD"]);
        write(root, "after.txt", "uncommitted\n");
        workspace.keep().unwrap();
        let before = workspace.changes().unwrap();
        assert!(before.added.iter().any(|c| c.path.starts_with(".git")));
        let files = tree(workspace.root());
        let metadata = tree(&workspace.root().join(".git"));
        let patch = workspace.patch().unwrap();
        assert!(patch.contains("+committed") && patch.contains("+uncommitted"));
        assert!(!patch.contains(".git/"));
        let exported = workspace.branch("outside").unwrap();
        assert_ne!(exported, internal.trim());
        assert_eq!(git(&source, &["rev-parse", "outside^"]), base);
        assert_eq!(git(&source, &["show", "outside:README.md"]), "committed\n");
        assert_eq!(
            git(&source, &["show", "outside:after.txt"]),
            "uncommitted\n"
        );
        assert_eq!(git(&source, &["branch", "--list", "inside"]), "");
        assert_eq!(git(&source, &["rev-parse", "HEAD"]), base);
        assert_eq!(git(&source, &["status", "--porcelain"]), "");
        assert_eq!(git(workspace.root(), &["rev-parse", "HEAD"]), internal);
        // A layer compares against the live source. Its listing can shrink
        // when publishing the branch adds an identical Git object there.
        assert_eq!(tree(workspace.root()), files);
        assert_eq!(tree(&workspace.root().join(".git")), metadata);
    }
}

#[test]
fn a_branch_is_one_commit_on_the_base_and_the_source_is_as_it_was() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    project(&source);
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    let root = workspace.root().to_path_buf();
    write(&root, "README.md", "two\n");
    write(&root, "new.txt", "n\n");
    let base = git(&source, &["rev-parse", "HEAD"]);
    let head = git(&source, &["rev-parse", "HEAD"]);
    let status = git(&source, &["status", "--porcelain"]);
    let current = git(&source, &["branch", "--show-current"]);

    let commit = workspace.branch("feature/x").unwrap();

    assert_eq!(git(&source, &["rev-parse", "feature/x"]).trim(), commit);
    assert_eq!(git(&source, &["rev-parse", "feature/x^"]), base);
    assert_eq!(git(&source, &["show", "feature/x:README.md"]), "two\n");
    assert_eq!(git(&source, &["show", "feature/x:new.txt"]), "n\n");
    assert_eq!(git(&source, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&source, &["status", "--porcelain"]), status);
    assert_eq!(git(&source, &["branch", "--show-current"]), current);
    assert_eq!(
        fs::read_to_string(source.join("README.md")).unwrap(),
        "one\n"
    );
}

#[test]
fn a_branch_that_exists_or_has_a_bad_name_is_refused_and_writes_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    project(&source);
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    write(workspace.root(), "README.md", "two\n");
    let current = git(&source, &["branch", "--show-current"]);
    let refs = git(&source, &["for-each-ref"]);

    let exists = workspace.branch(current.trim()).unwrap_err();
    assert_eq!(exists.code(), ErrorCode::BranchExists);
    let invalid = workspace.branch("a..b").unwrap_err();
    assert_eq!(invalid.code(), ErrorCode::BranchInvalid);

    assert_eq!(git(&source, &["for-each-ref"]), refs);
}

#[test]
fn a_folder_that_is_not_a_git_repository_has_no_patch_or_branch() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("plain");
    write(&source, "a.txt", "a\n");
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    write(workspace.root(), "a.txt", "b\n");

    assert_eq!(
        workspace.patch().unwrap_err().code(),
        ErrorCode::NotARepository
    );
    assert_eq!(
        workspace.branch("x").unwrap_err().code(),
        ErrorCode::NotARepository
    );
}

#[test]
fn a_patch_or_a_branch_changes_nothing_in_the_copy() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("project");
    project(&source);
    let workspace = cloner(temp.path()).clone_workspace(&source).unwrap();
    write(workspace.root(), "README.md", "two\n");
    // Content that the base already has: git would refresh that object's time in the copy, unless it
    // writes to a copy of the objects.
    write(workspace.root(), "copy-of-a.txt", "a\n");
    let before = workspace.list().unwrap().changeset;

    workspace.patch().unwrap();
    workspace.branch("feature/y").unwrap();

    assert_eq!(workspace.list().unwrap().changeset, before);
    assert_eq!(
        before.changed.len(),
        1,
        "only README.md changed: {before:?}"
    );
    assert_eq!(
        before.added.len(),
        1,
        "only copy-of-a.txt was added: {before:?}"
    );
}

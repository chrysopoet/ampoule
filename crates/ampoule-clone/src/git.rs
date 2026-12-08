//! The git steps of a patch and of a branch of a kept copy (ADR 0054). This module is the only code
//! that runs `git`. The patch and the branch are written in a scratch repository, with a copy of the
//! copy's objects, so nothing is written into the copy's own `.git`, which would be a change of the
//! copy. Every call runs without a shell.

use std::fs;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use ampoule_sandbox::{Change, Changeset, Error, Kind};

use crate::{copy, Strategy};

/// The object id that `update-index --index-info` takes to remove a path.
const NULL_ID: &str = "0000000000000000000000000000000000000000";
/// The temporary ref a branch's commit is given in the copy, so the source can fetch it.
const HANDOFF: &str = "refs/heads/ampoule-handoff";
/// The message of a branch's commit.
const MESSAGE: &str = "Changes made in a sandbox copy";

/// The `HEAD` commit of the project at `source`, when it is a git repository with a commit. Git is
/// run only where the project keeps its own `.git`, so a folder inside another repository has none.
pub(crate) fn head_of(source: &Path) -> Option<String> {
    if !source.join(".git").exists() {
        return None;
    }
    let commit = run(
        git(source, None).args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]),
        None,
    )
    .ok()?;
    let commit = String::from_utf8(commit).ok()?;
    let commit = commit.trim();
    (!commit.is_empty()).then(|| commit.to_string())
}

/// The copy's changes as one git patch against `base`, with `--binary`, which `git apply` takes.
pub(crate) fn patch(root: &Path, base: &str, changes: &Changeset) -> Result<String, Error> {
    let scratch = Scratch::new(root)?;
    stage(&scratch, root, base, changes)?;
    let patch = run(
        scratch.git(root).args([
            "diff",
            "--cached",
            "--binary",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base,
        ]),
        None,
    )?;
    String::from_utf8(patch).map_err(|error| Error::WorkspaceFailed(io::Error::other(error)))
}

/// Creates branch `name` in the repository at `source`, with one commit on `base` that holds the
/// copy's changes, and returns the commit's id. The working tree, index and current branch of
/// `source` are not changed. Nothing is written to `source` when the branch exists or is not a valid
/// name.
pub(crate) fn branch(
    root: &Path,
    base: &str,
    changes: &Changeset,
    source: &Path,
    name: &str,
) -> Result<String, Error> {
    let full = format!("refs/heads/{name}");
    if !succeeds(git(source, None).args(["check-ref-format", &full]))? {
        return Err(Error::BranchInvalid {
            name: name.to_string(),
        });
    }
    if succeeds(git(source, None).args(["show-ref", "--verify", "--quiet", &full]))? {
        return Err(Error::BranchExists {
            name: name.to_string(),
        });
    }
    let scratch = Scratch::new(root)?;
    stage(&scratch, root, base, changes)?;
    let tree = text(run(scratch.git(root).arg("write-tree"), None)?)?;
    let commit = text(run(
        scratch
            .git(root)
            .args(["commit-tree", &tree, "-p", base, "-m", MESSAGE]),
        None,
    )?)?;
    // The source fetches the commit, with the objects it needs, from a branch of the scratch
    // repository, which is removed with it.
    run(
        scratch.git(root).args(["update-ref", HANDOFF, &commit]),
        None,
    )?;
    run(
        git(source, None)
            .args(["fetch", "--no-tags", "--no-write-fetch-head"])
            .arg(&scratch.git_dir)
            .arg(format!("{HANDOFF}:{full}")),
        None,
    )?;
    Ok(commit)
}

/// Builds `index` as `base` with the changeset applied to it: each file and link of the copy as it
/// is now, and each deleted path removed. The files are hashed in one git process, as ADR 0054
/// measured it; a link is hashed by its target.
fn stage(scratch: &Scratch, root: &Path, base: &str, changes: &Changeset) -> Result<(), Error> {
    run(scratch.git(root).args(["read-tree", base]), None)?;
    // The copy's own git state (a commit made in the copy, say) is not part of the project's files.
    let outside = |list: &[Change]| -> Vec<Change> {
        list.iter()
            .filter(|change| !in_git(&change.path))
            .cloned()
            .collect()
    };
    let added = outside(&changes.added);
    let changed = outside(&changes.changed);
    let deleted = outside(&changes.deleted);
    let mut files: Vec<&Change> = Vec::new();
    let mut records: Vec<u8> = Vec::new();
    for change in added.iter().chain(&changed) {
        match change.kind {
            Kind::Directory => {}
            Kind::File => files.push(change),
            Kind::Symlink => {
                let target =
                    fs::read_link(root.join(&change.path)).map_err(Error::WorkspaceFailed)?;
                let target = target.to_str().ok_or_else(|| not_text(&change.path))?;
                let id = text(run(
                    scratch.git(root).args(["hash-object", "-w", "--stdin"]),
                    Some(target.as_bytes().to_vec()),
                )?)?;
                record(&mut records, "120000", &id, &change.path)?;
            }
        }
    }
    if !files.is_empty() {
        let mut listed = String::new();
        for change in &files {
            listed.push_str(path_text(&change.path)?);
            listed.push('\n');
        }
        let ids = text(run(
            scratch
                .git(root)
                .args(["hash-object", "-w", "--stdin-paths"]),
            Some(listed.into_bytes()),
        )?)?;
        let ids: Vec<&str> = ids.lines().collect();
        if ids.len() != files.len() {
            return Err(Error::GitUnavailable(io::Error::other(format!(
                "git hashed {} files, not {}",
                ids.len(),
                files.len()
            ))));
        }
        for (change, id) in files.iter().zip(ids) {
            let mode = if executable(&root.join(&change.path)) {
                "100755"
            } else {
                "100644"
            };
            record(&mut records, mode, id, &change.path)?;
        }
    }
    for change in deleted
        .iter()
        .filter(|change| change.kind != Kind::Directory)
    {
        record(&mut records, "0", NULL_ID, &change.path)?;
    }
    run(
        scratch
            .git(root)
            .args(["update-index", "-z", "--index-info"]),
        Some(records),
    )?;
    Ok(())
}

/// Whether a path is inside the copy's `.git` folder.
fn in_git(path: &Path) -> bool {
    path.components().next() == Some(Component::Normal(".git".as_ref()))
}

/// One NUL-terminated `--index-info` record: a mode, an id and a path.
fn record(out: &mut Vec<u8>, mode: &str, id: &str, path: &Path) -> Result<(), Error> {
    out.extend_from_slice(format!("{mode} {id}\t").as_bytes());
    out.extend_from_slice(path_text(path)?.as_bytes());
    out.push(0);
    Ok(())
}

/// A path as text, for git. A path with a line break cannot be given to git's list of paths.
fn path_text(path: &Path) -> Result<&str, Error> {
    let text = path.to_str().ok_or_else(|| not_text(path))?;
    if text.contains('\n') {
        return Err(Error::WorkspaceFailed(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} has a line break, which a git patch cannot hold",
                path.display()
            ),
        )));
    }
    Ok(text)
}

fn not_text(path: &Path) -> Error {
    Error::WorkspaceFailed(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} is not UTF-8, which a git patch cannot hold",
            path.display()
        ),
    ))
}

/// Whether a file is executable by its owner, which is the mode git records.
#[cfg(unix)]
fn executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> bool {
    false
}

/// The scratch repository a patch or a branch is written in: a bare repository in a temporary folder,
/// whose objects are the copy's (through its alternates), with its own index. It is removed with the
/// value.
struct Scratch {
    _dir: tempfile::TempDir,
    /// The bare repository's folder.
    git_dir: PathBuf,
    /// The temporary index.
    index: PathBuf,
}

impl Scratch {
    /// A scratch repository whose objects are a copy of the copy's. Git refreshes the time of an
    /// object it finds in an alternate store, which would change the copy, so the copy's objects are
    /// copied, by cloning where the system can (ADR 0054).
    fn new(root: &Path) -> Result<Scratch, Error> {
        let dir = tempfile::tempdir().map_err(Error::WorkspaceFailed)?;
        let git_dir = dir.path().join("scratch.git");
        run(
            Command::new("git")
                .args(["init", "--bare", "-q"])
                .arg(&git_dir),
            None,
        )?;
        let objects = git_dir.join("objects");
        fs::remove_dir_all(&objects).map_err(Error::WorkspaceFailed)?;
        copy::copy_tree(
            &root.join(".git").join("objects"),
            &objects,
            Strategy::Clone,
        )
        .map_err(Error::WorkspaceFailed)?;
        Ok(Scratch {
            index: dir.path().join("index"),
            git_dir,
            _dir: dir,
        })
    }

    /// A git command run in `root`, where the paths of a changeset are relative, with this scratch
    /// repository and its index.
    fn git(&self, root: &Path) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(root)
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_INDEX_FILE", &self.index);
        command
    }
}

/// A git command for the repository at `dir`, with the index at `index` when one is given.
fn git(dir: &Path, index: Option<&Path>) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    command
}

/// Runs a git command with `input` on its standard input, and returns its standard output. A git
/// that cannot be started, or that exits with a failure, is [`Error::GitUnavailable`], with its
/// standard error as the detail.
fn run(command: &mut Command, input: Option<Vec<u8>>) -> Result<Vec<u8>, Error> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(Error::GitUnavailable)?;
    // The input is written by another thread, so git can write its output while it reads it.
    let writer = match (input, child.stdin.take()) {
        (Some(bytes), Some(mut stdin)) => Some(thread::spawn(move || stdin.write_all(&bytes))),
        _ => None,
    };
    let output = child.wait_with_output().map_err(Error::GitUnavailable)?;
    if let Some(writer) = writer {
        // A git that exits early closes its input: its own failure is in the status below.
        let _ = writer.join();
    }
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(Error::GitUnavailable(io::Error::other(format!(
        "git exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))))
}

/// Whether a git command succeeds. Its standard output is not read.
fn succeeds(command: &mut Command) -> Result<bool, Error> {
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(Error::GitUnavailable)?;
    Ok(output.success())
}

/// The output of a git command as text, without its line end.
fn text(output: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(output)
        .map(|text| text.trim().to_string())
        .map_err(|error| Error::GitUnavailable(io::Error::other(error)))
}

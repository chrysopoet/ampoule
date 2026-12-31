//! Measures what it costs to learn a workspace's changes, for ledgerbook: a tree of `--files`
//! files of 64 bytes, 100 to a folder, gets `--changes` changes after the workspace starts, and
//! one way of reading them is timed. Prints one run as JSON, with `start_ms` (the workspace made
//! or the line's first image) and `changes_ms` (the changes read), and fails (exit 3) when the
//! changes found are not the ones made.
//!
//! | `--what` | Reads |
//! |---|---|
//! | `copy` | a copy (`DiskCloner`): its `list`, the snapshot of the copy against its start |
//! | `layer` | a layer (`LayerCloner`), as the VM sandbox uses it: its `list`, from the upper folder |
//! | `line-diff` | `poet-vm-layer`: the line of the folder refreshed by walk, then `poet_vm_image::diff` with the image before (rejected, ADR 494k) |
//!
//! ```sh
//! cargo build --release -p poet-sandbox-clone --example changeset
//! ledgerbook run -- target/release/examples/changeset TREE SCRATCH --what copy
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use poet_sandbox::{Changeset, Cloner, LAYER_UPPER};
use poet_sandbox_clone::{DiskCloner, LayerCloner};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let (Some(tree), Some(scratch), Some(what)) = (args.first(), args.get(1), value("--what"))
    else {
        eprintln!("changeset: usage: changeset TREE SCRATCH --what copy|layer|line-diff [--files N] [--changes N]");
        return ExitCode::from(2);
    };
    let files: usize = value("--files").map_or(100_000, |v| v.parse().unwrap_or(100_000));
    let changes: usize = value("--changes").map_or(100, |v| v.parse().unwrap_or(100));
    let (tree, scratch) = (PathBuf::from(tree), PathBuf::from(scratch));
    make_tree(&tree, files);
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("sandbox measurement requires a valid workspace");
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;
    let (start, read, found) = match what.as_str() {
        "copy" => {
            let started = Instant::now();
            let workspace = DiskCloner::new(scratch.join("copies"))
                .clone_workspace(&tree)
                .expect("sandbox measurement requires a valid workspace");
            let start = ms(started);
            change(workspace.root(), changes);
            let started = Instant::now();
            let set = workspace
                .changes()
                .expect("sandbox measurement requires a valid workspace");
            (start, ms(started), count(&set))
        }
        "layer" => {
            let started = Instant::now();
            let workspace = LayerCloner::new(scratch.join("layers"))
                .clone_workspace(&tree)
                .expect("sandbox measurement requires a valid workspace");
            let start = ms(started);
            let upper = workspace
                .layer()
                .expect("sandbox measurement requires a valid workspace")
                .dir
                .join(LAYER_UPPER);
            write_upper(&tree, &upper, changes);
            let started = Instant::now();
            let set = workspace
                .changes()
                .expect("sandbox measurement requires a valid workspace");
            (start, ms(started), count(&set))
        }
        "line-diff" => {
            let copy = scratch.join("copy");
            clone_tree(&tree, &copy);
            let line = poet_vm_layer::Line::new(scratch.join("line"));
            let source = poet_vm_layer::DirSource::new(&copy);
            let started = Instant::now();
            line.refresh(&source)
                .expect("sandbox measurement requires a valid workspace");
            let start = ms(started);
            let before = line
                .current()
                .expect("a refreshed workspace has a current image")
                .expect("sandbox measurement requires a valid workspace");
            change(&copy, changes);
            let started = Instant::now();
            line.refresh(&source)
                .expect("sandbox measurement requires a valid workspace");
            let after = line
                .current()
                .expect("a refreshed workspace has a current image")
                .expect("sandbox measurement requires a valid workspace");
            let mut n = 0;
            poet_vm_image::diff(&before.image(), &after.image(), &mut |_, _| n += 1)
                .expect("sandbox measurement requires a valid workspace");
            (start, ms(started), n)
        }
        other => {
            eprintln!("changeset: unknown --what {other}");
            return ExitCode::from(2);
        }
    };
    let _ = fs::remove_dir_all(&scratch);
    let load = load_1m();
    println!(
        r#"{{"what":"{what}","files":{files},"changes":{changes},"found":{found},"start_ms":{start:.3},"changes_ms":{read:.3},"passed":{},"load_1m":{load}}}"#,
        found == changes
    );
    if found == changes {
        ExitCode::SUCCESS
    } else {
        eprintln!("changeset: {what} found {found} changes, {changes} were made");
        ExitCode::from(3)
    }
}

fn count(set: &Changeset) -> usize {
    set.added.len() + set.changed.len() + set.deleted.len()
}

/// The tree: `files` files of 64 bytes, 100 to a folder, made once.
fn make_tree(dir: &Path, files: usize) {
    if dir.join(".made").exists() {
        return;
    }
    let _ = fs::remove_dir_all(dir);
    for i in 0..files {
        let folder = dir.join(format!("d{:04}", i / 100));
        if i % 100 == 0 {
            fs::create_dir_all(&folder).expect("sandbox measurement requires a valid workspace");
        }
        fs::write(folder.join(format!("f{:03}.txt", i % 100)), [b'x'; 64])
            .expect("sandbox measurement requires a valid workspace");
    }
    fs::write(dir.join(".made"), b"").expect("sandbox measurement requires a valid workspace");
}

fn clone_tree(tree: &Path, to: &Path) {
    let status = std::process::Command::new("cp")
        .args(["-c", "-R", "-p"])
        .arg(tree)
        .arg(to)
        .status()
        .expect("sandbox measurement requires a valid workspace");
    assert!(status.success(), "the tree could not be cloned");
}

/// The folders that get the changes: `n / 5` of them, spread over the tree.
fn folders(tree: &Path, n: usize) -> Vec<PathBuf> {
    let mut all: Vec<String> = fs::read_dir(tree)
        .expect("sandbox measurement requires a valid workspace")
        .map(|e| {
            e.expect("sandbox measurement requires a valid workspace")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with('d'))
        .collect();
    all.sort();
    let groups = (n / 5).max(1).min(all.len());
    let step = all.len() / groups;
    all.iter()
        .step_by(step)
        .take(groups)
        .map(|f| tree.join(f))
        .collect()
}

/// Five changes in each folder: a file rewritten with its size kept, two files written longer, a
/// file removed and a file made.
fn change(tree: &Path, n: usize) {
    for at in folders(tree, n) {
        fs::write(at.join("f000.txt"), [b'y'; 64])
            .expect("sandbox measurement requires a valid workspace");
        fs::write(at.join("f001.txt"), [b'y'; 65])
            .expect("sandbox measurement requires a valid workspace");
        fs::write(at.join("f002.txt"), [b'y'; 66])
            .expect("sandbox measurement requires a valid workspace");
        fs::remove_file(at.join("f003.txt"))
            .expect("sandbox measurement requires a valid workspace");
        fs::write(at.join("new.txt"), b"new")
            .expect("sandbox measurement requires a valid workspace");
    }
}

/// Five changes in each folder as the guest leaves them in a layer's upper folder: four files
/// written there with other bytes, and one made.
fn write_upper(tree: &Path, upper: &Path, n: usize) {
    for at in folders(tree, n) {
        let folder = upper.join(
            at.file_name()
                .expect("sandbox measurement requires a valid workspace"),
        );
        fs::create_dir_all(&folder).expect("sandbox measurement requires a valid workspace");
        for name in ["f000.txt", "f001.txt", "f002.txt", "f003.txt"] {
            fs::write(folder.join(name), [b'y'; 64])
                .expect("sandbox measurement requires a valid workspace");
        }
        fs::write(folder.join("new.txt"), b"new")
            .expect("sandbox measurement requires a valid workspace");
    }
}

fn load_1m() -> f64 {
    let out = std::process::Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.split_whitespace()
        .find_map(|w| w.parse().ok())
        .unwrap_or(-1.0)
}

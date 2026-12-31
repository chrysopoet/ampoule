//! Kept copies used by several processes at once, through poet-sandbox's libraries alone. The
//! test binary runs itself again as each child: `child` does the work an environment variable names,
//! and nothing when it is not set.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use poet_sandbox::{Changeset, Cloner, Conflicts, Error, ErrorCode, KeptCopies, KeptId};
use poet_sandbox_clone::{DiskCloner, DiskKept};

const CHILD: &str = "POET_SANDBOX_CONSUMER_KEPT_CHILD";

fn spawn(kept: &Path, id: &KeptId, role: &str) -> std::process::Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture", "--test-threads", "1"])
        .env(CHILD, format!("{}|{id}|{role}", kept.display()))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap()
}

/// What a child does: `apply` lists and applies the even files many times, `discard` writes and
/// discards the odd ones, `hold` holds a session lease until it is killed.
#[test]
fn child() {
    let Ok(job) = std::env::var(CHILD) else {
        return;
    };
    let mut parts = job.split('|');
    let kept = DiskKept::new(PathBuf::from(parts.next().unwrap()));
    let id = KeptId::parse(parts.next().unwrap()).unwrap();
    match parts.next().unwrap() {
        "apply" => {
            for _ in 0..30 {
                let mut copy = kept.open(&id).unwrap();
                let listed = copy.list().unwrap();
                let even = Changeset {
                    changed: listed
                        .changeset
                        .changed
                        .iter()
                        .filter(|c| even(&c.path))
                        .cloned()
                        .collect(),
                    ..Changeset::default()
                };
                match copy.apply(&listed.only(&even)) {
                    Ok(_) | Err(Error::ChangeMoved { .. }) => {}
                    Err(other) => panic!("{other:?}"),
                }
            }
        }
        "discard" => {
            for round in 0..30 {
                let mut copy = kept.open(&id).unwrap();
                let name = format!("f{}.txt", 2 * (round % 10) + 1);
                fs::write(copy.root().join(&name), format!("round {round}")).unwrap();
                let listed = copy.list().unwrap();
                let odd = Changeset {
                    changed: listed
                        .changeset
                        .changed
                        .iter()
                        .filter(|c| !even(&c.path))
                        .cloned()
                        .collect(),
                    ..Changeset::default()
                };
                copy.discard(&odd, Conflicts::Take).unwrap();
            }
        }
        "hold" => {
            let _lease = kept.open_for_session(&id).unwrap();
            println!("held");
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        other => panic!("{other}"),
    }
}

fn even(path: &Path) -> bool {
    let name = path.to_string_lossy();
    name.trim_start_matches('f')
        .trim_end_matches(".txt")
        .parse::<u32>()
        .is_ok_and(|n| n % 2 == 0)
}

struct Place {
    _dir: tempfile::TempDir,
    source: PathBuf,
    kept: PathBuf,
    id: KeptId,
    root: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir_all(&source).unwrap();
    for n in 0..20 {
        fs::write(source.join(format!("f{n}.txt")), "start").unwrap();
    }
    let kept = dir.path().join("kept");
    let cloner = DiskCloner::new(dir.path().join("copies")).with_kept(&kept);
    let mut workspace = cloner.clone_workspace(&source).unwrap();
    for n in (0..20).step_by(2) {
        fs::write(workspace.root().join(format!("f{n}.txt")), "from the copy").unwrap();
    }
    let id = workspace.keep().unwrap();
    let root = workspace.root().to_path_buf();
    Place {
        _dir: dir,
        source,
        kept,
        id,
        root,
    }
}

/// Two processes apply and discard one kept copy at the same time, many rounds: neither fails, the
/// state stays whole, every even file was applied, and every odd file is the source's again.
#[test]
fn two_processes_apply_and_discard_one_kept_copy_and_its_state_stays_whole() {
    let place = place();
    let mut children = [
        spawn(&place.kept, &place.id, "apply"),
        spawn(&place.kept, &place.id, "discard"),
    ];
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let kept = DiskKept::new(&place.kept);
    let copy = kept.open(&place.id).unwrap();
    let left = copy.list().unwrap().changeset;
    assert!(left.is_empty(), "{left:?}");
    for n in 0..20 {
        let text = fs::read_to_string(place.source.join(format!("f{n}.txt"))).unwrap();
        let expected = if n % 2 == 0 { "from the copy" } else { "start" };
        assert_eq!(text, expected, "f{n}.txt");
        let copied = fs::read_to_string(place.root.join(format!("f{n}.txt"))).unwrap();
        assert_eq!(copied, expected, "f{n}.txt in the copy");
    }
}

/// A session lease held by another process refuses a second session with `kept_copy_busy`, and a
/// delete; once that process is killed, the lease is free.
#[test]
fn a_lease_held_by_another_process_is_refused_and_freed_when_it_dies() {
    let place = place();
    let mut holder = spawn(&place.kept, &place.id, "hold");
    let mut lines = BufReader::new(holder.stdout.take().unwrap()).lines();
    // libtest prints "test child ... " before the test runs, so the line ends with it.
    assert!(lines.any(|line| line.unwrap().ends_with("held")));
    let kept = DiskKept::new(&place.kept);
    assert_eq!(
        kept.open_for_session(&place.id)
            .map(|_| ())
            .err()
            .map(|e| e.code()),
        Some(ErrorCode::KeptCopyBusy)
    );
    assert_eq!(
        kept.delete(&place.id).err().map(|e| e.code()),
        Some(ErrorCode::KeptCopyBusy)
    );
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(kept.open_for_session(&place.id).is_ok());
}

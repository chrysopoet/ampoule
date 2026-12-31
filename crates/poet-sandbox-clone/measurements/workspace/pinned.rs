//! Exercise the two workspace adapters on the same disposable project.
use poet_sandbox::{Change, Changeset, Cloner};
use poet_sandbox_clone::{DiskCloner, LayerCloner};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn digest(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let source = poet_vm_layer::DirSource::new(path);
    for byte in poet_vm_image::build::digest(&source).expect("fixture digest") {
        write!(text, "{byte:02x}").expect("digest text");
    }
    text
}

fn edit(path: &Path) {
    std::fs::write(path.join("Cargo.toml"), "[workspace]\nmembers = []\n").expect("modify");
    std::fs::write(path.join("note.txt"), "added\n").expect("add");
}

fn main() {
    let dir = PathBuf::from(std::env::var_os("V").expect("scratch"));
    let trial = tempfile::tempdir_in(&dir).expect("disposable trial");
    let source = trial.path().join("source");
    let copies = trial.path().join("copies");
    std::fs::create_dir(&copies).expect("copies");
    assert!(std::process::Command::new("cp")
        .arg("-cR")
        .arg(dir.join("fixture"))
        .arg(&source)
        .status()
        .expect("APFS clone")
        .success());
    let initial = digest(&source);
    let cloner: Box<dyn Cloner> = match std::env::args().nth(1).as_deref() {
        Some("layer") => Box::new(LayerCloner::new(copies)),
        Some("disk") => Box::new(DiskCloner::new(copies)),
        Some("identify") => {
            edit(&source);
            println!("{initial} {}", digest(&source));
            return;
        }
        _ => panic!("choose layer or disk"),
    };
    assert_eq!(
        initial,
        "7cd382443631431d250abac13a6eed9dd0a2442aeaa49b70fe52bf30150de8d0"
    );
    let start = Instant::now();
    let mut workspace = cloner.clone_workspace(&source).expect("workspace");
    let clone = start.elapsed().as_micros();
    edit(workspace.root());
    let start = Instant::now();
    let pending = workspace.list().expect("list");
    let list = start.elapsed().as_micros();
    let expected = Changeset {
        added: vec![Change::file("note.txt")],
        changed: vec![Change::file("Cargo.toml")],
        deleted: vec![],
    };
    assert_eq!(pending.changeset, expected);
    assert_eq!(digest(&source), initial);
    let start = Instant::now();
    let applied = workspace.apply(&pending).expect("apply");
    let apply = start.elapsed().as_micros();
    assert!(applied.refused.is_empty());
    assert_eq!(applied.written, expected);
    workspace.delete().expect("delete copy");
    assert_eq!(
        digest(&source),
        "bb099bdf40d863130ebc7b688a989514286986fdb8a16240a8d4e6cb1d546542"
    );
    println!(r#"{{"clone":{clone},"list":{list},"apply":{apply},"passed":true}}"#);
}

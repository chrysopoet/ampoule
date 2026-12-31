//! Ledgerbook fixture for the two workspace calls made by Run::apply.
use std::path::PathBuf;
use std::time::Instant;

use poet_sandbox::Cloner;
use poet_sandbox_clone::LayerCloner;

fn main() {
    let dir = PathBuf::from(std::env::var_os("V").expect("scratch volume"));
    let fixture = dir.join("fixture");
    let target = tempfile::tempdir_in(&dir).expect("empty destination");
    let mut layer = LayerCloner::new(dir.join("layers"))
        .clone_workspace(target.path())
        .expect("layer");
    let tree = layer.root().join("go");
    assert!(std::process::Command::new("cp")
        .arg("-cR")
        .arg(fixture.join("go"))
        .arg(&tree)
        .status()
        .expect("APFS clone")
        .success());
    let receipt = layer.list().expect("receipt").changeset;
    assert_eq!(receipt.added.len(), receipt.len());
    let paths = receipt.len();
    assert!(paths > 15000);
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let pending = layer.list().expect("listing").only(&receipt);
    let list = ms(start);
    let apply = Instant::now();
    let applied = layer.apply(&pending).expect("apply");
    let write = ms(apply);
    let total = ms(start);
    assert!(applied.refused.is_empty());
    assert_eq!(applied.written, receipt);
    let source = poet_vm_layer::DirSource::new(target.path());
    let digest = poet_vm_image::build::digest(&source).expect("read installed tree");
    let hex = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hex,
        "8175eb7c755743b8e3b4981432e93a80021e5c0dd23dfe8582db38d6e3007008"
    );
    layer.delete().expect("delete layer");
    println!(r#"{{"paths":{paths},"list":{list},"apply":{write},"total":{total}}}"#);
}

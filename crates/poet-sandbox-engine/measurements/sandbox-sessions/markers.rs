//! Pack a small project with three untagged regenerable folders into a real disk.
use std::fs;
use std::sync::Arc;
use std::time::Instant;

use poet_sandbox::{Hide, Unseen};
use poet_sandbox_engine::compose::{Composed, OverlaySource};

fn main() {
    let hidden = match std::env::args().nth(1).as_deref() {
        Some("before") => false,
        Some("after") => true,
        _ => panic!("expected before or after"),
    };
    let dir = tempfile::tempdir().expect("temporary fixture");
    let root = dir.path().join("root");
    let lower = dir.path().join("lower");
    let upper = dir.path().join("upper");
    for folder in [&root, &lower, &upper] {
        fs::create_dir(folder).expect("fixture directory");
    }
    fs::write(lower.join("Cargo.toml"), "[workspace]").expect("manifest");
    fs::write(lower.join("source"), "keep").expect("source file");
    let folders = ["target", ".venv", "__pycache__"];
    for name in folders {
        fs::create_dir(lower.join(name)).expect("cache folder");
        fs::write(lower.join(name).join("data"), vec![1u8; 8 << 20]).expect("cache data");
    }
    fs::write(lower.join(".venv/pyvenv.cfg"), "home = /usr").expect("virtual environment marker");
    let out = dir.path().join("world.img");
    let start = Instant::now();
    let view = Arc::new(Unseen::new(&lower, &Hide::default()));
    let source = OverlaySource::new(&lower, &upper).hiding(view);
    let composed = Composed::new(&root, vec![]).with_overlay("/work", &lower, source);
    poet_vm_layer::snapshot(&composed, &out).expect("snapshot");
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let mapped = poet_vm_layer::MappedImage::open(&out).expect("mapped disk");
    let image = mapped.image();
    assert!(image.find(b"work/source").expect("source lookup").is_some());
    for name in folders {
        let path = format!("work/{name}/data");
        let absent = image.find(path.as_bytes()).expect("cache lookup").is_none();
        assert_eq!(absent, hidden, "{path}");
    }
    let bytes = fs::metadata(out).expect("disk length").len();
    println!(r#"{{"bytes":{bytes},"ms":{ms}}}"#);
}

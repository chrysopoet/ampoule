//! A layer on belljar's machine (ADR nbn5): the runner shows the caller's folder under the layer's
//! upper folder, and writes a run's changes into the upper folder in overlayfs's form, which the
//! layer workspace reads and applies.

#![cfg(target_os = "macos")]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use poet_sandbox::{Cloner, Kind, LAYER_UPPER};
use poet_sandbox_clone::LayerCloner;
use poet_sandbox_engine::apply::{write_changes, Target};
use poet_sandbox_engine::compose::{Composed, OverlaySource};
use poet_sandbox_upper::{classify, Upper};
use poet_vm_image::layer::{Capacity, Layer, LayerLayout};

const NS: i64 = 1_700_000_000_000_000_000;

fn kind(path: &Path) -> Option<Upper> {
    classify(path).unwrap().map(|(kind, _)| kind)
}

fn read(image: &poet_vm_image::Image<'_>, path: &[u8]) -> Option<Vec<u8>> {
    let entry = image.find(path).unwrap()?;
    Some(image.content(&entry).unwrap().to_vec())
}

#[test]
fn a_runs_changes_under_a_layer_reach_its_upper_folder_and_the_layer_workspace_applies_them() {
    let dir = tempfile::tempdir().unwrap();
    let (project, root, layers) = (
        dir.path().join("project"),
        dir.path().join("root"),
        dir.path().join("layers"),
    );
    for folder in [&project, &root, &layers] {
        fs::create_dir(folder).unwrap();
    }
    fs::write(project.join("old.txt"), "old").unwrap();
    fs::create_dir_all(project.join("gone")).unwrap();
    fs::write(project.join("gone/inside"), "x").unwrap();
    fs::create_dir_all(project.join("keep")).unwrap();
    fs::write(project.join("keep/a.txt"), "a").unwrap();
    fs::write(project.join("keep/b.txt"), "b").unwrap();
    fs::create_dir_all(project.join("sub/deep")).unwrap();
    fs::set_permissions(project.join("sub"), fs::Permissions::from_mode(0o750)).unwrap();
    fs::write(project.join("sub/deep/x.txt"), "x").unwrap();
    fs::create_dir_all(project.join("again")).unwrap();
    fs::write(project.join("again/stale.txt"), "stale").unwrap();
    fs::write(project.join("swap"), "a file").unwrap();

    let workspace = LayerCloner::new(&layers).clone_workspace(&project).unwrap();
    let layer = workspace.layer().expect("a layer");
    let upper = layer.dir.join(LAYER_UPPER);
    fs::create_dir_all(&upper).unwrap();
    let overlay = || {
        Composed::new(&root, vec![]).with_overlay(
            "/work",
            &layer.lower,
            OverlaySource::new(&layer.lower, &upper),
        )
    };

    // The world as the run began, and the run's writes under /work.
    let image_path = dir.path().join("world.img");
    poet_vm_layer::snapshot(&overlay(), &image_path).unwrap();
    let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
    let image = mapped.image();
    let capacity = Capacity {
        entries: 64,
        path_bytes: 4096,
        extents: 64,
        data_pages: 64,
    };
    let mut mem = vec![0u8; LayerLayout::new(capacity).unwrap().total as usize];
    let mut run = Layer::new(&mut mem, &image, capacity, 64).unwrap();
    run.create_file(b"work/new.txt", 0o640, NS).unwrap();
    run.write(b"work/new.txt", 0, b"from the run", NS).unwrap();
    run.write(b"work/old.txt", 0, b"OLD", NS).unwrap();
    run.remove(b"work/gone/inside").unwrap();
    run.remove(b"work/gone").unwrap();
    run.remove(b"work/keep/a.txt").unwrap();
    run.write(b"work/sub/deep/x.txt", 0, b"X", NS).unwrap();
    run.remove(b"work/again/stale.txt").unwrap();
    run.remove(b"work/again").unwrap();
    run.mkdir(b"work/again", 0o755, NS).unwrap();
    run.create_file(b"work/again/fresh.txt", 0o644, NS).unwrap();
    run.symlink(b"work/link", b"new.txt", NS).unwrap();
    run.remove(b"work/swap").unwrap();
    run.mkdir(b"work/swap", 0o755, NS).unwrap();
    run.create_file(b"work/swap/in.txt", 0o644, NS).unwrap();
    let targets = [
        Target {
            at: vec![],
            host: root.clone(),
            writable: true,
            lower: None,
        },
        Target {
            at: b"work".to_vec(),
            host: upper.clone(),
            writable: true,
            lower: Some(poet_sandbox_engine::apply::Lower::Folder(
                layer.lower.clone(),
            )),
        },
    ];
    write_changes(&run.view(), &targets).unwrap();

    // The caller's folder is untouched; the upper folder holds the changes in overlayfs's form.
    assert_eq!(fs::read_to_string(project.join("old.txt")).unwrap(), "old");
    assert!(project.join("gone/inside").exists());
    assert_eq!(kind(&upper.join("new.txt")), Some(Upper::File));
    assert_eq!(fs::read_to_string(upper.join("old.txt")).unwrap(), "OLD");
    assert_eq!(kind(&upper.join("gone")), Some(Upper::Whiteout));
    assert_eq!(kind(&upper.join("keep/a.txt")), Some(Upper::Whiteout));
    assert!(
        !upper.join("keep/b.txt").exists(),
        "an unchanged file stays below"
    );
    assert_eq!(
        kind(&upper.join("keep")),
        Some(Upper::Directory { opaque: false })
    );
    let copied = fs::metadata(upper.join("sub"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        copied, 0o750,
        "a folder is copied up with the lower one's mode"
    );
    // A folder made again hides what the run removed from it, by a whiteout of each entry;
    // a folder that replaced a file hides the lower one whole.
    assert_eq!(kind(&upper.join("again/stale.txt")), Some(Upper::Whiteout));
    assert_eq!(
        kind(&upper.join("swap")),
        Some(Upper::Directory { opaque: true })
    );
    assert_eq!(kind(&upper.join("link")), Some(Upper::Symlink));

    // The next world sees the lower folder under the upper one.
    let next_path = dir.path().join("next.img");
    poet_vm_layer::snapshot(&overlay(), &next_path).unwrap();
    let next = poet_vm_layer::MappedImage::open(&next_path).unwrap();
    let next = next.image();
    assert_eq!(read(&next, b"work/old.txt").as_deref(), Some(&b"OLD"[..]));
    assert_eq!(read(&next, b"work/keep/b.txt").as_deref(), Some(&b"b"[..]));
    assert!(next.find(b"work/keep/a.txt").unwrap().is_none());
    assert!(next.find(b"work/gone").unwrap().is_none());
    assert!(next.find(b"work/again/stale.txt").unwrap().is_none());
    assert!(next.find(b"work/again/fresh.txt").unwrap().is_some());
    assert!(next.find(b"work/swap/in.txt").unwrap().is_some());
    assert_eq!(
        read(&next, b"work/sub/deep/x.txt").as_deref(),
        Some(&b"X"[..])
    );
    let new = next.find(b"work/new.txt").unwrap().unwrap();
    assert_eq!(new.mode() & 0o777, 0o640);

    // The layer workspace reads the upper folder and applies it.
    let mut workspace = workspace;
    let pending = workspace.list().unwrap();
    let changes = workspace.changes().unwrap();
    let names = |list: &[poet_sandbox::Change]| {
        let mut names: Vec<String> = list
            .iter()
            .map(|change| poet_sandbox::relative_text(&change.path))
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        names(&changes.added),
        ["again/fresh.txt", "link", "new.txt", "swap/in.txt"]
    );
    // A file the run made a folder is one change, of a folder.
    assert_eq!(
        names(&changes.changed),
        ["old.txt", "sub/deep/x.txt", "swap"]
    );
    assert_eq!(
        names(&changes.deleted),
        ["again/stale.txt", "gone", "gone/inside", "keep/a.txt"]
    );
    assert!(changes
        .added
        .iter()
        .any(|change| change.kind == Kind::Symlink));
    workspace.apply(&pending).unwrap();
    assert_eq!(
        fs::read_to_string(project.join("new.txt")).unwrap(),
        "from the run"
    );
    assert_eq!(fs::read_to_string(project.join("old.txt")).unwrap(), "OLD");
    assert!(!project.join("gone").exists());
    assert!(!project.join("keep/a.txt").exists());
    assert!(!project.join("again/stale.txt").exists());
    assert!(project.join("again/fresh.txt").exists());
    assert!(project.join("swap/in.txt").exists());
    workspace.delete().unwrap();
}

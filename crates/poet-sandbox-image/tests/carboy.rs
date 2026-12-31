//! The image writer: the contract of the port, and what the disk holds, read back with
//! `poet-vm-image`'s own reader. The cases use symlinks, modes and hard links, so they run where
//! the system has them.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use poet_sandbox::{sidecar_path, DiskWriter};
use poet_sandbox_image::CarboyWriter;
use poet_sandbox_testkit::disk_contract::Subject;
use poet_vm_image::Kind;

struct ImageWriter;

impl Subject for ImageWriter {
    fn writer(&self) -> Box<dyn DiskWriter> {
        Box::new(CarboyWriter)
    }
}

poet_sandbox_testkit::disk_contract!(ImageWriter);

fn write(source: &Path, out: &Path) -> std::path::PathBuf {
    let image = out.join("grant.img");
    CarboyWriter
        .write(source, &image, &AtomicBool::new(false))
        .expect("a disk");
    image
}

fn read(image: &poet_vm_image::Image<'_>, path: &str) -> Vec<u8> {
    let entry = image
        .find(path.as_bytes())
        .expect("a lookup")
        .expect("the path is in the image");
    let mut buf = vec![0u8; entry.size() as usize];
    let n = image.read_at(&entry, 0, &mut buf).expect("the file reads");
    buf.truncate(n);
    buf
}

/// The producer is pinned to the bytes it writes for a fixed folder. When this fails because the
/// bytes changed, raise `poet_sandbox_image::LAYOUT` and pin the new digests with it: kept packs are
/// then written again rather than read in a form they were not written in.
#[test]
fn the_producer_is_pinned_to_the_bytes_it_writes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src");
    fs::create_dir_all(source.join("bin")).unwrap();
    fs::write(source.join("bin/tool"), "#!/bin/sh\necho tool\n").unwrap();
    fs::write(source.join("big"), vec![7u8; 20_000]).unwrap();
    std::os::unix::fs::symlink("bin/tool", source.join("link")).unwrap();
    fs::set_permissions(source.join("bin/tool"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(source.join("big"), fs::Permissions::from_mode(0o644)).unwrap();
    for folder in [source.join("bin"), source.clone()] {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let disk = CarboyWriter
        .write(
            &source,
            &dir.path().join("pinned.img"),
            &AtomicBool::new(false),
        )
        .expect("a disk");
    assert_eq!(
        (
            CarboyWriter.producer(),
            disk.digest.as_str(),
            disk.sidecar_digest.as_str()
        ),
        (
            "poet-sandbox-image layout 1, poet-vm-image format 2".to_string(),
            "c0f54b80d6ac77ed405f09640d02cc78b14c14b21f5a3ef7467685503993b9a1",
            "8f91467a4b53037f7d6977fcdae3e627227e17782da6c4f0944e0e52090b6aa6"
        )
    );
}

/// The image holds the files with their bytes and permission bits, the folders, and a symlink as
/// written; a file of 16 KiB or more and a small one both read back.
#[test]
fn the_image_holds_the_folder_with_its_modes_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src");
    fs::create_dir_all(source.join("bin")).unwrap();
    fs::write(source.join("bin/tool"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(source.join("bin/tool"), fs::Permissions::from_mode(0o755)).unwrap();
    let big: Vec<u8> = (0..40_000u32).map(|n| (n % 251) as u8).collect();
    fs::write(source.join("big"), &big).unwrap();
    std::os::unix::fs::symlink("bin/tool", source.join("link")).unwrap();
    let image = write(&source, dir.path());

    let mapped = poet_vm_layer::MappedImage::open(&image).expect("a snapshot image");
    let image = mapped.image();
    assert_eq!(read(&image, "bin/tool"), b"#!/bin/sh\n");
    assert_eq!(read(&image, "big"), big);
    let tool = image.find(b"bin/tool").unwrap().unwrap();
    assert_eq!(tool.mode() & 0o7777, 0o755);
    assert_eq!(tool.modified(), (0, 0), "no time is kept");
    let link = image.find(b"link").unwrap().unwrap();
    assert_eq!(link.kind(), Kind::Symlink);
    assert_eq!(image.link_target(&link).unwrap(), b"bin/tool");
    assert_eq!(image.find(b"bin").unwrap().unwrap().kind(), Kind::Folder);
}

/// The sidecar is the one `poet-vm-erofs` makes from the image: a function of the image alone.
#[test]
fn the_sidecar_is_the_one_poet_vm_erofs_makes_from_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src");
    fs::create_dir_all(source.join("a/b")).unwrap();
    for n in 0..50 {
        fs::write(source.join(format!("a/b/f{n}")), vec![b'x'; n * 700]).unwrap();
    }
    let image = write(&source, dir.path());
    let mapped = poet_vm_layer::MappedImage::open(&image).unwrap();
    let made = poet_vm_erofs::sidecar(&mapped.image()).expect("a sidecar");
    assert_eq!(fs::read(sidecar_path(&image)).unwrap(), made.bytes);
}

/// A hard-linked file is a file under each of its names, with the same bytes.
#[test]
fn a_hard_linked_file_is_a_file_under_each_name() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("one"), "shared").unwrap();
    fs::hard_link(source.join("one"), source.join("two")).unwrap();
    let image = write(&source, dir.path());
    let mapped = poet_vm_layer::MappedImage::open(&image).unwrap();
    assert_eq!(read(&mapped.image(), "one"), b"shared");
    assert_eq!(read(&mapped.image(), "two"), b"shared");
}

/// A folder that is a file is refused, and nothing is written.
#[test]
fn a_source_that_is_not_a_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("file"), "x").unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let result = CarboyWriter.write(
        &dir.path().join("file"),
        &out.join("1.img"),
        &AtomicBool::new(false),
    );
    assert!(matches!(
        result,
        Err(poet_sandbox::Error::GrantImageFailed(_))
    ));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

//! The carboy writer: the contract of the port, and what the disk holds, read back with carboy's
//! own reader. The cases use symlinks, modes and hard links, so they run where the system has them.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use ampoule_carboy::CarboyWriter;
use ampoule_sandbox::{sidecar_path, DiskWriter};
use ampoule_testkit::disk_contract::Subject;
use carboy::Kind;

struct Carboy;

impl Subject for Carboy {
    fn writer(&self) -> Box<dyn DiskWriter> {
        Box::new(CarboyWriter)
    }
}

ampoule_testkit::disk_contract!(Carboy);

fn write(source: &Path, out: &Path) -> std::path::PathBuf {
    let image = out.join("grant.img");
    CarboyWriter
        .write(source, &image, &AtomicBool::new(false))
        .expect("a disk");
    image
}

fn read(image: &carboy::Image<'_>, path: &str) -> Vec<u8> {
    let entry = image
        .find(path.as_bytes())
        .expect("a lookup")
        .expect("the path is in the image");
    let mut buf = vec![0u8; entry.size() as usize];
    let n = image.read_at(&entry, 0, &mut buf).expect("the file reads");
    buf.truncate(n);
    buf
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

    let mapped = carboy_fs::MappedImage::open(&image).expect("a carboy image");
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

/// The sidecar is the one carboy makes from the image: a function of the image alone.
#[test]
fn the_sidecar_is_the_one_carboy_makes_from_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src");
    fs::create_dir_all(source.join("a/b")).unwrap();
    for n in 0..50 {
        fs::write(source.join(format!("a/b/f{n}")), vec![b'x'; n * 700]).unwrap();
    }
    let image = write(&source, dir.path());
    let mapped = carboy_fs::MappedImage::open(&image).unwrap();
    let made = carboy_erofs::sidecar(&mapped.image()).expect("a sidecar");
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
    let mapped = carboy_fs::MappedImage::open(&image).unwrap();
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
        Err(ampoule_sandbox::Error::GrantImageFailed(_))
    ));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

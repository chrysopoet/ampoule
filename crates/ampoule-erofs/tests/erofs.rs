//! The erofs writer: the contract of the port, and what the image holds, read back with the library's
//! own reader. The cases use symlinks, modes and hard links, so they run where the system has them.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ampoule_erofs::ErofsWriter;
use ampoule_sandbox::{DiskWriter, Error};
use ampoule_testkit::disk_contract::Subject;
use fs_core::BlockRead;
use fs_erofs::Filesystem;

struct Erofs;

impl Subject for Erofs {
    fn writer(&self) -> Box<dyn DiskWriter> {
        Box::new(ErofsWriter)
    }
}

ampoule_testkit::disk_contract!(Erofs);

/// The image's bytes as a device the library's reader can open.
struct Bytes(Vec<u8>);

impl BlockRead for Bytes {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> fs_core::Result<()> {
        let start = offset as usize;
        let end = start + buf.len();
        match self.0.get(start..end) {
            Some(slice) => {
                buf.copy_from_slice(slice);
                Ok(())
            }
            None => Err(fs_core::Error::ShortRead {
                offset,
                want: buf.len(),
                got: 0,
            }),
        }
    }

    fn size_bytes(&self) -> u64 {
        self.0.len() as u64
    }
}

fn open(image: &std::path::Path) -> Filesystem {
    let bytes = fs::read(image).expect("the image");
    Filesystem::open(Arc::new(Bytes(bytes))).expect("a file system the reader accepts")
}

fn read(fs: &Filesystem, path: &str) -> Vec<u8> {
    let inode = fs.lookup_path(path).expect("the path is in the image");
    let mut buf = vec![0u8; inode.size as usize];
    fs.read_file(&inode, 0, &mut buf).expect("the file reads");
    buf
}

#[test]
fn the_image_holds_what_the_folder_holds() {
    let dir = tempfile::tempdir().expect("a folder");
    let source = dir.path().join("pack");
    fs::create_dir_all(source.join("bin")).expect("folders");
    fs::create_dir_all(source.join("lib/deep")).expect("folders");
    fs::write(source.join("bin/tool"), "#!/bin/sh\necho hi\n").expect("a file");
    fs::set_permissions(source.join("bin/tool"), fs::Permissions::from_mode(0o755)).expect("mode");
    fs::write(source.join("lib/deep/data"), vec![7u8; 10_000]).expect("a file");
    fs::write(source.join("empty"), "").expect("an empty file");
    std::os::unix::fs::symlink("tool", source.join("bin/link")).expect("a link");
    let image = dir.path().join("pack.img");
    let made = ErofsWriter
        .write(&source, &image, &AtomicBool::new(false))
        .expect("an image");
    assert_eq!(made.skipped, 0);

    let fs = open(&image);
    assert_eq!(read(&fs, "bin/tool"), b"#!/bin/sh\necho hi\n");
    assert_eq!(read(&fs, "lib/deep/data"), vec![7u8; 10_000]);
    assert_eq!(read(&fs, "empty"), b"");
    let tool = fs.lookup_path("bin/tool").expect("the tool");
    assert_eq!(tool.mode & 0o7777, 0o755);
    let link = fs.lookup_path("bin/link").expect("the link");
    assert_eq!(fs.read_symlink_target(&link).expect("a target"), b"tool");
}

#[test]
fn files_and_folders_are_owned_by_root_and_have_no_time() {
    let dir = tempfile::tempdir().expect("a folder");
    let source = dir.path().join("pack");
    fs::create_dir(&source).expect("a folder");
    fs::write(source.join("a"), "x").expect("a file");
    let image = dir.path().join("pack.img");
    ErofsWriter
        .write(&source, &image, &AtomicBool::new(false))
        .expect("an image");
    let fs = open(&image);
    let inode = fs.lookup_path("a").expect("a file");
    assert_eq!((inode.uid, inode.gid, inode.mtime), (0, 0, 0));
}

#[test]
fn a_hard_link_is_a_file_under_each_name() {
    let dir = tempfile::tempdir().expect("a folder");
    let source = dir.path().join("pack");
    fs::create_dir(&source).expect("a folder");
    fs::write(source.join("a"), "same").expect("a file");
    fs::hard_link(source.join("a"), source.join("b")).expect("a link");
    let image = dir.path().join("pack.img");
    ErofsWriter
        .write(&source, &image, &AtomicBool::new(false))
        .expect("an image");
    let fs = open(&image);
    assert_eq!(read(&fs, "a"), b"same");
    assert_eq!(read(&fs, "b"), b"same");
}

#[test]
fn a_file_is_not_a_folder_to_write() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("f");
    fs::write(&file, "x").expect("a file");
    let result = ErofsWriter.write(&file, &dir.path().join("pack.img"), &AtomicBool::new(false));
    assert!(matches!(result, Err(Error::GrantImageFailed(_))));
}

/// `fsck.erofs` of erofs-utils accepts an image of the writer, with files, a symlink and a hard link.
/// It runs the tool in a container, so it needs Docker and the network, and is in the local groups.
#[test]
#[ignore = "needs Docker and the network"]
fn fsck_erofs_accepts_the_image() {
    let dir = tempfile::tempdir().expect("a folder");
    let source = dir.path().join("pack");
    fs::create_dir_all(source.join("bin")).expect("folders");
    fs::write(source.join("bin/tool"), vec![1u8; 100_000]).expect("a file");
    std::os::unix::fs::symlink("tool", source.join("bin/link")).expect("a link");
    fs::hard_link(source.join("bin/tool"), source.join("bin/again")).expect("a hard link");
    ErofsWriter
        .write(
            &source,
            &dir.path().join("pack.img"),
            &AtomicBool::new(false),
        )
        .expect("an image");
    let status = std::process::Command::new("docker")
        .args(["run", "--rm", "-v"])
        .arg(format!("{}:/img:ro", dir.path().display()))
        .args([
            "alpine:3",
            "sh",
            "-c",
            "apk add -q erofs-utils >/dev/null 2>&1 && fsck.erofs /img/pack.img",
        ])
        .status()
        .expect("docker");
    assert!(status.success(), "fsck.erofs refused the image");
}

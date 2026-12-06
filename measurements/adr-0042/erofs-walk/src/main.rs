//! A trial: a directory, symlinks included, written as an EROFS image by the library of rust-fs-erofs.
use fs_erofs::mkfs::{build_image_to, BuildOptions, Content, Node, NodeMeta};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn walk(path: &Path) -> std::io::Result<Node<'static>> {
    let meta = std::fs::symlink_metadata(path)?;
    let mode = (meta.permissions().mode() & 0o7777) as u16;
    let ft = meta.file_type();
    if ft.is_symlink() {
        let target = std::fs::read_link(path)?.to_string_lossy().into_owned();
        return Ok(Node::Symlink {
            mode: 0o120777,
            target,
            meta: NodeMeta::default(),
            xattrs: vec![],
        });
    }
    if ft.is_dir() {
        let mut entries = BTreeMap::new();
        for e in std::fs::read_dir(path)? {
            let e = e?;
            entries.insert(e.file_name().to_string_lossy().into_owned(), walk(&e.path())?);
        }
        return Ok(Node::Dir {
            mode: 0o040000 | mode,
            entries,
            meta: NodeMeta::default(),
            xattrs: vec![],
        });
    }
    let p = path.to_path_buf();
    Ok(Node::StreamedFile {
        mode: 0o100000 | mode,
        content: Content::new(meta.len(), move || std::fs::File::open(p)),
        meta: NodeMeta::default(),
        xattrs: vec![],
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = walk(Path::new(&args[1])).expect("walk");
    let mut out = std::fs::File::create(&args[2]).expect("create");
    let n = build_image_to(root, 12, BuildOptions::default(), &mut out).expect("build");
    println!("{n} bytes");
}

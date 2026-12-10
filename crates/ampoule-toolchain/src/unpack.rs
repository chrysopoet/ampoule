//! Unpacking a part (ADR 0027). An archive is untrusted input: an entry may only be a file, a folder
//! or a link, under a relative path of plain names; a link may not point outside the pack; and
//! nothing is written through a link, so whatever an archive holds, unpacking writes only inside the
//! folder it is given. Modes are kept, without set-id bits; owners and times are not.

use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use crate::{Layout, ToolchainError};

fn invalid(detail: impl Into<String>) -> ToolchainError {
    ToolchainError::Invalid {
        detail: detail.into(),
    }
}

fn store(source: io::Error) -> ToolchainError {
    ToolchainError::StoreFailed(source)
}

/// The plain names of a relative path, or `None` for one with a root, a prefix or a `..`.
fn plain(path: &Path) -> Option<Vec<String>> {
    let mut names = vec![];
    for component in path.components() {
        match component {
            Component::Normal(name) => names.push(name.to_str()?.to_string()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(names)
}

/// Whether the link at `at` (names from the pack's root) with target `target` stays inside the
/// pack, read as written.
fn link_stays_inside(at: &[String], target: &Path) -> bool {
    if ampoule_sandbox::is_absolute_text(&target.to_string_lossy()) {
        return false;
    }
    let mut depth = at.len().saturating_sub(1) as isize;
    for component in target.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// Refuses to go on when an ancestor of `path`, below `root`, is a link: nothing is written through
/// one.
fn no_link_above(root: &Path, names: &[String]) -> Result<(), ToolchainError> {
    let mut at = root.to_path_buf();
    for name in &names[..names.len().saturating_sub(1)] {
        at.push(name);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(invalid(format!(
                    "{} is written through a link",
                    names.join("/")
                )))
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// The link, made by the sandbox crate's one function on every system (ADR 0080).
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    ampoule_sandbox::make_symlink(target, link)
}

/// The tar inside `archive`, gzip or xz by its first bytes. An xz archive is decoded to a file
/// beside it first (the decoder writes, and tar reads).
fn open_tar(archive: &Path) -> Result<Box<dyn Read>, ToolchainError> {
    let mut magic = [0u8; 6];
    let mut file = fs::File::open(archive).map_err(store)?;
    let n = file.read(&mut magic).map_err(store)?;
    let file = fs::File::open(archive).map_err(store)?;
    if n >= 2 && magic[..2] == [0x1f, 0x8b] {
        return Ok(Box::new(flate2::read::GzDecoder::new(file)));
    }
    if n == 6 && magic == [0xfd, b'7', b'z', b'X', b'Z', 0] {
        let mut name = archive.file_name().unwrap_or_default().to_os_string();
        name.push(".tar");
        let plain = archive.with_file_name(name);
        let mut out = io::BufWriter::new(fs::File::create(&plain).map_err(store)?);
        lzma_rs::xz_decompress(&mut io::BufReader::new(file), &mut out)
            .map_err(|e| invalid(format!("not an xz archive ({e})")))?;
        io::Write::flush(&mut out).map_err(store)?;
        drop(out);
        return Ok(Box::new(fs::File::open(&plain).map_err(store)?));
    }
    Err(invalid("an archive that is neither gzip nor xz"))
}

/// Unpacks the tar `archive` (gzip or xz) into `into`, without its one top folder: every entry must
/// be in the same top folder, which is not kept.
pub(crate) fn unpack_top(archive: &Path, into: &Path) -> Result<(), ToolchainError> {
    unpack_tar(archive, into, true)
}

/// Unpacks `archive` into `into`; with `strip_top`, without its one top folder, and with links only
/// inside the pack; without it, as a whole root, whose links may be absolute (ADR 0028).
fn unpack_tar(archive: &Path, into: &Path, strip_top: bool) -> Result<(), ToolchainError> {
    let mut tar = tar::Archive::new(open_tar(archive)?);
    let mut top: Option<String> = None;
    fs::create_dir_all(into).map_err(store)?;
    for entry in tar
        .entries()
        .map_err(|e| invalid(format!("not a gzip tar ({e})")))?
    {
        let mut entry = entry.map_err(|e| invalid(format!("an entry cannot be read ({e})")))?;
        let path = entry
            .path()
            .map_err(|e| invalid(format!("a path cannot be read ({e})")))?
            .into_owned();
        let names =
            plain(&path).ok_or_else(|| invalid(format!("{} leaves the pack", path.display())))?;
        if !strip_top {
            if !names.is_empty() {
                write_entry(&mut entry, into, &names, true)?;
            }
            continue;
        }
        let Some((first, rest)) = names.split_first() else {
            continue;
        };
        match &top {
            None => top = Some(first.clone()),
            Some(seen) if seen != first => {
                return Err(invalid(format!(
                    "{} is outside the top folder {seen}",
                    path.display()
                )))
            }
            Some(_) => {}
        }
        if rest.is_empty() {
            continue;
        }
        write_entry(&mut entry, into, rest, false)?;
    }
    Ok(())
}

/// Writes one entry at `names` under `root`.
fn write_entry<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    root: &Path,
    names: &[String],
    absolute_links: bool,
) -> Result<(), ToolchainError> {
    no_link_above(root, names)?;
    let target: PathBuf = names.iter().collect();
    let dest = root.join(&target);
    let mode = entry.header().mode().unwrap_or(0o644);
    let kind = entry.header().entry_type();
    if kind.is_dir() {
        fs::create_dir_all(&dest).map_err(store)?;
        return set_mode(&dest, mode | 0o700).map_err(store);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(store)?;
    }
    if kind.is_symlink() {
        let link = entry
            .link_name()
            .map_err(|e| invalid(format!("a link cannot be read ({e})")))?
            .ok_or_else(|| invalid(format!("{} is a link to nothing", target.display())))?
            .into_owned();
        let absolute = ampoule_sandbox::is_absolute_text(&link.to_string_lossy());
        if !(absolute_links && absolute) && !link_stays_inside(names, &link) {
            return Err(invalid(format!(
                "{} links to {}, outside the pack",
                target.display(),
                link.display()
            )));
        }
        return symlink(&link, &dest).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                invalid(format!("{} is in the archive twice", target.display()))
            }
            _ => store(e),
        });
    }
    if kind.is_hard_link() {
        // A hard link is a copy of a file the archive wrote before, under a plain name inside the
        // pack: the pack keeps no hard links, so the store's image holds a file under each name.
        let from = entry
            .link_name()
            .map_err(|e| invalid(format!("a link cannot be read ({e})")))?
            .ok_or_else(|| invalid(format!("{} is a link to nothing", target.display())))?
            .into_owned();
        let from_names = plain(&from)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| invalid(format!("{} links to {}", target.display(), from.display())))?;
        no_link_above(root, &from_names)?;
        let source: PathBuf = from_names.iter().collect();
        let source = root.join(source);
        let meta = fs::symlink_metadata(&source).map_err(|_| {
            invalid(format!(
                "{} is a hard link to {}, which is not there",
                target.display(),
                from.display()
            ))
        })?;
        if !meta.is_file() {
            return Err(invalid(format!(
                "{} is a hard link to {}, which is not a file",
                target.display(),
                from.display()
            )));
        }
        if dest.exists() {
            return Err(invalid(format!(
                "{} is in the archive twice",
                target.display()
            )));
        }
        fs::copy(&source, &dest).map_err(store)?;
        return set_mode(&dest, mode | 0o600).map_err(store);
    }
    if !(kind.is_file() || kind == tar::EntryType::Continuous) {
        return Err(invalid(format!(
            "{} is not a file, a folder or a link",
            target.display()
        )));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)
        .map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                invalid(format!("{} is in the archive twice", target.display()))
            }
            _ => store(e),
        })?;
    io::copy(entry, &mut file)
        .map_err(|e| invalid(format!("{} cannot be read ({e})", target.display())))?;
    set_mode(&dest, mode | 0o600).map_err(store)
}

/// Unpacks the Wolfi package `archive` (ADR 0039) into `into`, as a root: its gzip members are read
/// as one tar, the entries named with a leading dot are skipped (the signature, `.PKGINFO`, the
/// install scripts: nothing in them is used or run), and the others are written under the rules of
/// any archive of a pack. Several packages unpack into one folder; a file that two of them hold is
/// refused.
fn unpack_apk(archive: &Path, into: &Path, omits: &[String]) -> Result<(), ToolchainError> {
    let file = fs::File::open(archive).map_err(store)?;
    let mut tar = tar::Archive::new(flate2::read::MultiGzDecoder::new(file));
    fs::create_dir_all(into).map_err(store)?;
    for entry in tar
        .entries()
        .map_err(|e| invalid(format!("not an apk ({e})")))?
    {
        let mut entry = entry.map_err(|e| invalid(format!("an entry cannot be read ({e})")))?;
        let path = entry
            .path()
            .map_err(|e| invalid(format!("a path cannot be read ({e})")))?
            .into_owned();
        let names =
            plain(&path).ok_or_else(|| invalid(format!("{} leaves the pack", path.display())))?;
        if names.first().is_none_or(|first| first.starts_with('.')) {
            continue;
        }
        if omitted(&names, omits) {
            continue;
        }
        write_entry(&mut entry, into, &names, true)?;
    }
    Ok(())
}

/// Whether the entry at `names` is one of the pack's omitted paths, or under one.
fn omitted(names: &[String], omits: &[String]) -> bool {
    let path = names.join("/");
    omits
        .iter()
        .any(|omit| path == *omit || path.starts_with(&format!("{omit}/")))
}

/// Unpacks one part into the pack at `into`, by its layout. `omits` are the pack's omitted paths,
/// which an `apk` does not write.
pub(crate) fn unpack(
    archive: &Path,
    layout: Layout,
    into: &Path,
    omits: &[String],
) -> Result<(), ToolchainError> {
    match layout {
        Layout::Top => unpack_top(archive, into),
        Layout::Root => unpack_tar(archive, into, false),
        Layout::Apk => unpack_apk(archive, into, omits),
        Layout::Rust => {
            let staging = tempfile::tempdir_in(into.parent().unwrap_or(into)).map_err(store)?;
            unpack_top(archive, staging.path())?;
            install_rust(staging.path(), into)
        }
    }
}

/// Puts the files of the Rust installer unpacked at `staging` into `into`, as its `install.sh` would:
/// for each component its `components` file names, every `file:` and `dir:` its `manifest.in` lists.
fn install_rust(staging: &Path, into: &Path) -> Result<(), ToolchainError> {
    let read = |path: &Path| {
        fs::read_to_string(path)
            .map_err(|e| invalid(format!("{} cannot be read ({e})", path.display())))
    };
    for component in read(&staging.join("components"))?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        let comp = plain(Path::new(component))
            .filter(|n| n.len() == 1)
            .ok_or_else(|| invalid(format!("a component named {component}")))?;
        let base = staging.join(&comp[0]);
        for line in read(&base.join("manifest.in"))?
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
        {
            let (kind, rel) = line
                .split_once(':')
                .ok_or_else(|| invalid(format!("a manifest line {line}")))?;
            let names = plain(Path::new(rel))
                .filter(|n| !n.is_empty())
                .ok_or_else(|| invalid(format!("{rel} leaves the pack")))?;
            let target: PathBuf = names.iter().collect();
            no_link_above(into, &names)?;
            match kind {
                "file" | "dir" => copy_tree(&base.join(&target), &into.join(&target))?,
                _ => return Err(invalid(format!("a manifest line {line}"))),
            }
        }
    }
    Ok(())
}

/// Copies the file, link or folder `from` (inside the staging folder, which unpacking made) to `to`,
/// keeping links as links and modes.
fn copy_tree(from: &Path, to: &Path) -> Result<(), ToolchainError> {
    let meta = fs::symlink_metadata(from).map_err(store)?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(store)?;
    }
    if meta.file_type().is_symlink() {
        let link = fs::read_link(from).map_err(store)?;
        return symlink(&link, to).map_err(store);
    }
    if meta.is_dir() {
        fs::create_dir_all(to).map_err(store)?;
        for entry in fs::read_dir(from).map_err(store)? {
            let entry = entry.map_err(store)?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    fs::copy(from, to).map_err(store)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gzip tar of `entries`: (path, kind, content or link target, mode).
    fn archive(dir: &Path, entries: &[(&str, char, &str)]) -> PathBuf {
        let path = dir.join("a.tar.gz");
        let file = fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            file,
            flate2::Compression::fast(),
        ));
        for (name, kind, body) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o755);
            match kind {
                'd' => {
                    header.set_entry_type(tar::EntryType::Directory);
                    header.set_size(0);
                    builder.append_data(&mut header, name, io::empty()).unwrap();
                }
                'l' => {
                    header.set_entry_type(tar::EntryType::Symlink);
                    header.set_size(0);
                    builder.append_link(&mut header, name, body).unwrap();
                }
                'h' => {
                    header.set_entry_type(tar::EntryType::Link);
                    header.set_size(0);
                    builder.append_link(&mut header, name, body).unwrap();
                }
                _ => {
                    header.set_entry_type(tar::EntryType::Regular);
                    header.set_size(body.len() as u64);
                    builder
                        .append_data(&mut header, name, body.as_bytes())
                        .unwrap();
                }
            }
        }
        builder.into_inner().unwrap().finish().unwrap();
        path
    }

    /// Writes a raw entry path the builder would refuse (`..`, absolute), by patching the header.
    fn raw_archive(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join("raw.tar.gz");
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(1);
        header.set_mode(0o644);
        let bytes = name.as_bytes();
        header.as_old_mut().name[..bytes.len()].copy_from_slice(bytes);
        header.set_cksum();
        let mut data = header.as_bytes().to_vec();
        data.extend_from_slice(&[b'x'; 512]);
        data.extend_from_slice(&[0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(
            fs::File::create(&path).unwrap(),
            flate2::Compression::fast(),
        );
        io::Write::write_all(&mut gz, &data).unwrap();
        gz.finish().unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn the_top_folder_goes_and_files_links_and_modes_stay() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(
            dir.path(),
            &[
                ("node/", 'd', ""),
                ("node/bin/node", 'f', "#!binary"),
                ("node/bin/npm", 'l', "../lib/npm-cli.js"),
                ("node/lib/npm-cli.js", 'f', "js"),
            ],
        );
        let into = dir.path().join("pack");
        unpack_top(&a, &into).unwrap();
        assert_eq!(
            fs::read_to_string(into.join("bin/node")).unwrap(),
            "#!binary"
        );
        assert_eq!(
            fs::read_link(into.join("bin/npm")).unwrap(),
            Path::new("../lib/npm-cli.js")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(into.join("bin/node"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_root_keeps_its_absolute_links_and_has_no_top_folder() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(
            dir.path(),
            &[
                ("./usr/bin/busybox", 'f', "bb"),
                ("./usr/bin/ls", 'l', "/usr/bin/busybox"),
                ("./bin", 'l', "usr/bin"),
            ],
        );
        let into = dir.path().join("root");
        fs::create_dir_all(&into).unwrap();
        unpack(&a, Layout::Root, &into, &[]).unwrap();
        assert_eq!(
            fs::read_link(into.join("usr/bin/ls")).unwrap(),
            Path::new("/usr/bin/busybox")
        );
        assert_eq!(
            fs::read_to_string(into.join("usr/bin/busybox")).unwrap(),
            "bb"
        );
        // A root's entries still may not leave it, or write through a link.
        let b = archive(
            dir.path(),
            &[("./bin", 'l', "/usr/bin"), ("./bin/x", 'f', "1")],
        );
        let other = dir.path().join("other");
        fs::create_dir_all(&other).unwrap();
        assert_eq!(
            unpack(&b, Layout::Root, &other, &[]).unwrap_err().code(),
            "toolchain_invalid"
        );
    }

    #[test]
    fn an_xz_archive_is_read_as_a_gzip_one_is() {
        let dir = tempfile::tempdir().unwrap();
        let gz = archive(dir.path(), &[("zig/", 'd', ""), ("zig/zig", 'f', "binary")]);
        let mut tar = Vec::new();
        io::copy(
            &mut flate2::read::GzDecoder::new(fs::File::open(&gz).unwrap()),
            &mut tar,
        )
        .unwrap();
        let xz = dir.path().join("a.tar.xz");
        let mut out = fs::File::create(&xz).unwrap();
        lzma_rs::xz_compress(&mut io::Cursor::new(tar), &mut out).unwrap();
        drop(out);
        let into = dir.path().join("pack");
        unpack_top(&xz, &into).unwrap();
        assert_eq!(fs::read_to_string(into.join("zig")).unwrap(), "binary");
        let other = dir.path().join("a.zip");
        fs::write(&other, b"PK\x03\x04").unwrap();
        assert_eq!(
            unpack_top(&other, &dir.path().join("p2"))
                .unwrap_err()
                .code(),
            "toolchain_invalid"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_entry_a_pack_may_not_have_is_refused() {
        type Entries<'a> = Vec<(&'a str, char, &'a str)>;
        let cases: Vec<(&str, Entries)> = vec![
            ("two tops", vec![("a/x", 'f', "1"), ("b/y", 'f', "2")]),
            ("a link out", vec![("a/l", 'l', "../../etc/passwd")]),
            ("an absolute link", vec![("a/l", 'l', "/etc/passwd")]),
            ("a hard link", vec![("a/x", 'f', "1"), ("a/h", 'h', "a/x")]),
            (
                "written through a link",
                vec![("a/d", 'l', "e"), ("a/e/", 'd', ""), ("a/d/x", 'f', "1")],
            ),
            ("twice", vec![("a/x", 'f', "1"), ("a/x", 'f', "2")]),
        ];
        for (what, entries) in cases {
            let dir = tempfile::tempdir().unwrap();
            let a = archive(dir.path(), &entries);
            let error = unpack_top(&a, &dir.path().join("pack")).unwrap_err();
            assert_eq!(error.code(), "toolchain_invalid", "{what}: {error}");
        }
        for name in ["a/../../x", "/etc/x"] {
            let dir = tempfile::tempdir().unwrap();
            let a = raw_archive(dir.path(), name);
            let error = unpack_top(&a, &dir.path().join("pack")).unwrap_err();
            assert_eq!(error.code(), "toolchain_invalid", "{name}: {error}");
            assert!(!dir.path().join("x").exists());
        }
    }

    #[test]
    fn a_rust_installer_puts_what_its_manifest_lists_where_install_sh_would() {
        let dir = tempfile::tempdir().unwrap();
        let a = archive(
            dir.path(),
            &[
                ("rustc-1/components", 'f', "rustc\n"),
                ("rustc-1/install.sh", 'f', "#!/bin/sh\nexit 1\n"),
                (
                    "rustc-1/rustc/manifest.in",
                    'f',
                    "file:bin/rustc\ndir:lib/rustlib/etc\n",
                ),
                ("rustc-1/rustc/bin/rustc", 'f', "rustc"),
                ("rustc-1/rustc/lib/rustlib/etc/a", 'f', "a"),
            ],
        );
        let into = dir.path().join("pack");
        fs::create_dir_all(&into).unwrap();
        unpack(&a, Layout::Rust, &into, &[]).unwrap();
        assert_eq!(fs::read_to_string(into.join("bin/rustc")).unwrap(), "rustc");
        assert_eq!(
            fs::read_to_string(into.join("lib/rustlib/etc/a")).unwrap(),
            "a"
        );
        assert!(
            !into.join("install.sh").exists(),
            "the script is not part of the pack"
        );
    }

    /// A gzip member holding the tar of `entries`, without the tar's end marker, as the control part
    /// of an apk has it; `with_end` adds the marker, as the data part has it.
    fn member(entries: &[(&str, char, &str)], with_end: bool) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, kind, body) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o755);
            match kind {
                'd' => {
                    header.set_entry_type(tar::EntryType::Directory);
                    header.set_size(0);
                    builder.append_data(&mut header, name, io::empty()).unwrap();
                }
                'l' | 'h' => {
                    header.set_entry_type(if *kind == 'l' {
                        tar::EntryType::Symlink
                    } else {
                        tar::EntryType::Link
                    });
                    header.set_size(0);
                    builder.append_link(&mut header, name, body).unwrap();
                }
                _ => {
                    header.set_entry_type(tar::EntryType::Regular);
                    header.set_size(body.len() as u64);
                    builder
                        .append_data(&mut header, name, body.as_bytes())
                        .unwrap();
                }
            }
        }
        let bytes = if with_end {
            builder.into_inner().unwrap()
        } else {
            let written = builder.get_ref().clone();
            drop(builder);
            written
        };
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        io::Write::write_all(&mut gz, &bytes).unwrap();
        gz.finish().unwrap()
    }

    /// An apk: the control member, then the data member, as one file.
    fn apk(dir: &Path, name: &str, data: &[(&str, char, &str)]) -> PathBuf {
        let control = member(
            &[
                (".SIGN.RSA.key.rsa.pub", 'f', "signature"),
                (".PKGINFO", 'f', "pkgname = x"),
                (".post-install", 'f', "#!/bin/sh\ntouch /pwned"),
            ],
            false,
        );
        let mut bytes = control;
        bytes.extend(member(data, true));
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn an_apk_is_a_root_without_its_signature_its_info_and_its_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let a = apk(
            dir.path(),
            "gcc.apk",
            &[
                ("usr/", 'd', ""),
                ("usr/bin/", 'd', ""),
                ("usr/bin/gcc", 'f', "compiler"),
                ("usr/bin/cc", 'l', "gcc"),
                ("usr/bin/g++", 'h', "usr/bin/gcc"),
                ("lib64", 'l', "/usr/lib"),
            ],
        );
        let into = dir.path().join("pack");
        unpack(&a, Layout::Apk, &into, &[]).unwrap();
        assert_eq!(
            fs::read_to_string(into.join("usr/bin/gcc")).unwrap(),
            "compiler"
        );
        assert_eq!(
            fs::read_link(into.join("usr/bin/cc")).unwrap(),
            Path::new("gcc")
        );
        assert_eq!(
            fs::read_link(into.join("lib64")).unwrap(),
            Path::new("/usr/lib"),
            "an absolute link is kept, as in a root"
        );
        assert_eq!(
            fs::read_to_string(into.join("usr/bin/g++")).unwrap(),
            "compiler",
            "a hard link is a file with the same content"
        );
        assert!(!fs::symlink_metadata(into.join("usr/bin/g++"))
            .unwrap()
            .file_type()
            .is_symlink());
        let names: Vec<_> = fs::read_dir(&into)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.starts_with('.')),
            "no signature, info or script: {names:?}"
        );
    }

    #[test]
    fn several_apks_make_one_tree_and_a_file_in_two_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let a = apk(
            dir.path(),
            "a.apk",
            &[("usr/bin/", 'd', ""), ("usr/bin/one", 'f', "1")],
        );
        let b = apk(
            dir.path(),
            "b.apk",
            &[("usr/bin/", 'd', ""), ("usr/bin/two", 'f', "2")],
        );
        let into = dir.path().join("pack");
        unpack(&a, Layout::Apk, &into, &[]).unwrap();
        unpack(&b, Layout::Apk, &into, &[]).unwrap();
        assert!(into.join("usr/bin/one").is_file() && into.join("usr/bin/two").is_file());
        let again = apk(dir.path(), "c.apk", &[("usr/bin/one", 'f', "other")]);
        let error = unpack(&again, Layout::Apk, &into, &[]).unwrap_err();
        assert_eq!(error.code(), "toolchain_invalid");
    }

    #[test]
    fn an_apk_that_leaves_the_pack_or_links_to_what_is_not_there_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cases: [(&str, char, &str); 3] = [
            ("usr/ln", 'h', "usr/missing"),
            ("usr/outside", 'h', "../x"),
            ("usr/up", 'l', "../../../etc"),
        ];
        for (n, entry) in cases.iter().enumerate() {
            let a = apk(
                dir.path(),
                &format!("bad{n}.apk"),
                &[("usr/", 'd', ""), *entry],
            );
            let error =
                unpack(&a, Layout::Apk, &dir.path().join(format!("pack{n}")), &[]).unwrap_err();
            assert_eq!(error.code(), "toolchain_invalid", "{entry:?}");
        }
        // A path with `..`, which the tar builder will not write, patched into an archive.
        let raw = raw_archive(dir.path(), "../escape");
        let error = unpack(&raw, Layout::Apk, &dir.path().join("packraw"), &[]).unwrap_err();
        assert_eq!(error.code(), "toolchain_invalid");
    }
}

//! The fetch of a guest image: its archive downloaded through the [`Download`] port, checked
//! against its SHA-256, unpacked as a whole root beside the destination, its tree checked against
//! its digest, and moved into place in one rename. Nothing is kept from a failure.
//!
//! An archive is untrusted input: an entry may only be a file, a folder or a link, under a relative
//! path of plain names, and nothing is written through a link, so whatever an archive holds,
//! unpacking writes only inside the folder it is given. A root's links may be absolute: they are
//! resolved in the guest. Modes are kept without set-id bits; owners and times are not.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

/// The port that fetches a file. An adapter writes the body of `url` to the file `to`, which it
/// creates; it decides nothing about what it fetched, which [`fetch_image`] checks.
pub trait Download {
    /// Fetches `url` into `to`. An error says why, for people; the caller reports it as
    /// [`FetchError::FetchFailed`].
    fn fetch(&self, url: &str, to: &Path) -> io::Result<()>;
}

/// An image's archive as the build pins it: where it is, and the SHA-256 of its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    /// An `https` URL of a gzip tar of the image's root.
    pub url: String,
    /// Its SHA-256, as 64 lowercase hex digits.
    pub sha256: String,
}

/// Why an image could not be fetched. Each case is a constant identity, from [`FetchError::code`].
#[derive(Debug)]
pub enum FetchError {
    /// The download failed.
    FetchFailed {
        /// What was fetched.
        url: String,
        /// Why, as the adapter said.
        source: io::Error,
    },
    /// The archive or the unpacked tree is not the one pinned.
    Mismatch {
        /// What was checked.
        what: String,
        /// The digest pinned.
        expected: String,
        /// The digest found.
        found: String,
    },
    /// The archive holds what an image may not: an entry outside the root, written through a link,
    /// twice, or of another kind than a file, a folder or a link.
    Invalid {
        /// What it holds, for a person.
        detail: String,
    },
    /// The machine's disk refused a write.
    StoreFailed(io::Error),
}

impl FetchError {
    /// Every code [`FetchError::code`] gives.
    pub const CODES: &'static [&'static str] = &[
        "image_fetch_failed",
        "image_mismatch",
        "image_invalid",
        "image_store_failed",
    ];

    /// The constant identity of the error.
    pub fn code(&self) -> &'static str {
        match self {
            FetchError::FetchFailed { .. } => "image_fetch_failed",
            FetchError::Mismatch { .. } => "image_mismatch",
            FetchError::Invalid { .. } => "image_invalid",
            FetchError::StoreFailed(_) => "image_store_failed",
        }
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::FetchFailed { url, source } => {
                write!(f, "{url} could not be fetched: {source}")
            }
            FetchError::Mismatch {
                what,
                expected,
                found,
            } => write!(f, "{what} is {found}, and {expected} is pinned"),
            FetchError::Invalid { detail } => {
                write!(f, "the image's archive is not valid: {detail}")
            }
            FetchError::StoreFailed(source) => {
                write!(f, "the image could not be written: {source}")
            }
        }
    }
}

impl std::error::Error for FetchError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FetchError::FetchFailed { source, .. } | FetchError::StoreFailed(source) => {
                Some(source)
            }
            _ => None,
        }
    }
}

fn invalid(detail: impl Into<String>) -> FetchError {
    FetchError::Invalid {
        detail: detail.into(),
    }
}

fn store(source: io::Error) -> FetchError {
    FetchError::StoreFailed(source)
}

fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Fetches `archive`, checks it against its SHA-256, unpacks it as a root into a folder of its own
/// beside `dest`, checks the tree against `digest` ([`crate::tree_digest`]), and moves it to `dest`
/// in one rename. On any failure nothing is kept. A `dest` another run put there first is taken as
/// done. `progress` is told what is fetched, for the user.
pub fn fetch_image(
    archive: &Archive,
    digest: &str,
    dest: &Path,
    download: &dyn Download,
    progress: &dyn Fn(&str),
) -> Result<(), FetchError> {
    let parent = dest.parent().expect("a destination has a parent");
    let made_parent = !parent.exists();
    fs::create_dir_all(parent).map_err(store)?;
    let result = fetch_beside(archive, digest, dest, parent, download, progress);
    if result.is_err() && made_parent {
        // The folder this fetch made for the destination goes too, when nothing else is in it.
        let _ = fs::remove_dir(parent);
    }
    result
}

/// The body of [`fetch_image`], in a work folder in `parent` that is removed when it returns.
fn fetch_beside(
    archive: &Archive,
    digest: &str,
    dest: &Path,
    parent: &Path,
    download: &dyn Download,
    progress: &dyn Fn(&str),
) -> Result<(), FetchError> {
    let work = tempfile::Builder::new()
        .prefix(".fetch-")
        .tempdir_in(parent)
        .map_err(store)?;
    let tree = work.path().join("tree");
    fs::create_dir_all(&tree).map_err(store)?;
    progress(&archive.url);
    let file = work.path().join("archive");
    download
        .fetch(&archive.url, &file)
        .map_err(|source| FetchError::FetchFailed {
            url: archive.url.clone(),
            source,
        })?;
    let found = sha256_of(&file).map_err(store)?;
    if found != archive.sha256 {
        return Err(FetchError::Mismatch {
            what: archive.url.clone(),
            expected: archive.sha256.clone(),
            found,
        });
    }
    unpack_root(&file, &tree)?;
    fs::remove_file(&file).map_err(store)?;
    let found = crate::tree_digest(&tree).map_err(store)?;
    if found != digest {
        return Err(FetchError::Mismatch {
            what: format!("the tree fetched for {}", dest.display()),
            expected: digest.to_string(),
            found,
        });
    }
    match fs::rename(&tree, dest) {
        Ok(()) => Ok(()),
        Err(_) if dest.is_dir() => Ok(()),
        Err(error) => Err(store(error)),
    }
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

/// Whether the link at `at` (names from the root) with the relative target `target` stays inside
/// the root, read as written.
fn link_stays_inside(at: &[String], target: &Path) -> bool {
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

/// Refuses to go on when an ancestor of `names`, below `root`, is a link: nothing is written
/// through one.
fn no_link_above(root: &Path, names: &[String]) -> Result<(), FetchError> {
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

/// Sets a file's permission bits, without set-id bits or the sticky bit.
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    set_bits(path, mode & 0o777)
}

/// Sets a folder's permission bits and its sticky bit, as `/tmp` has it, without set-id bits.
fn set_folder_mode(path: &Path, mode: u32) -> io::Result<()> {
    set_bits(path, mode & 0o1777)
}

#[cfg(unix)]
fn set_bits(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_bits(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Unpacks the gzip tar `archive` into `into` as a whole root.
fn unpack_root(archive: &Path, into: &Path) -> Result<(), FetchError> {
    let file = fs::File::open(archive).map_err(store)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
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
            plain(&path).ok_or_else(|| invalid(format!("{} leaves the image", path.display())))?;
        if !names.is_empty() {
            write_entry(&mut entry, into, &names)?;
        }
    }
    Ok(())
}

/// Writes one entry at `names` under `root`.
fn write_entry<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    root: &Path,
    names: &[String],
) -> Result<(), FetchError> {
    no_link_above(root, names)?;
    let target: PathBuf = names.iter().collect();
    let dest = root.join(&target);
    let mode = entry.header().mode().unwrap_or(0o644);
    let kind = entry.header().entry_type();
    if kind.is_dir() {
        fs::create_dir_all(&dest).map_err(store)?;
        return set_folder_mode(&dest, mode | 0o700).map_err(store);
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
        if !absolute && !link_stays_inside(names, &link) {
            return Err(invalid(format!(
                "{} links to {}, outside the image",
                target.display(),
                link.display()
            )));
        }
        return ampoule_sandbox::make_symlink(&link, &dest).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                invalid(format!("{} is in the archive twice", target.display()))
            }
            _ => store(e),
        });
    }
    if kind.is_hard_link() {
        // A hard link is a copy of a file the archive wrote before, under a plain name inside the
        // root: the image keeps no hard links.
        let from = entry
            .link_name()
            .map_err(|e| invalid(format!("a link cannot be read ({e})")))?
            .ok_or_else(|| invalid(format!("{} is a link to nothing", target.display())))?
            .into_owned();
        let from_names = plain(&from)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| invalid(format!("{} links to {}", target.display(), from.display())))?;
        no_link_above(root, &from_names)?;
        let source = root.join(from_names.iter().collect::<PathBuf>());
        match fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_file() => {}
            _ => {
                return Err(invalid(format!(
                    "{} is a hard link to {}, which is not a file",
                    target.display(),
                    from.display()
                )))
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A download that serves files from memory, by URL.
    struct Served(HashMap<String, Vec<u8>>);

    impl Download for Served {
        fn fetch(&self, url: &str, to: &Path) -> io::Result<()> {
            let body = self
                .0
                .get(url)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "404"))?;
            fs::write(to, body)
        }
    }

    /// A gzip tar of `entries`: (path, kind, content or link target).
    fn archive(entries: &[(&str, char, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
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
        builder.into_inner().unwrap().finish().unwrap()
    }

    /// A gzip tar with one entry of a raw path the builder would refuse (`..`, absolute).
    #[cfg(unix)]
    fn raw_archive(name: &str) -> Vec<u8> {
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
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        io::Write::write_all(&mut gz, &data).unwrap();
        gz.finish().unwrap()
    }

    #[cfg(unix)]
    fn sha256(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Fetches `bytes` as an image with the tree digest `digest` (or the digest the tree has, when
    /// `None`) into `dir/image`.
    #[cfg(unix)]
    fn fetch(dir: &Path, bytes: Vec<u8>, digest: Option<&str>) -> Result<PathBuf, FetchError> {
        let url = "https://example.org/rootfs.tar.gz".to_string();
        let archive = Archive {
            url: url.clone(),
            sha256: sha256(&bytes),
        };
        let served = Served(HashMap::from([(url, bytes)]));
        let dest = dir.join("images/image");
        let digest = match digest {
            Some(d) => d.to_string(),
            None => {
                // The digest the tree has: unpacked once, aside.
                let aside = dir.join("aside");
                let file = dir.join("aside.tar.gz");
                served.fetch(&archive.url, &file).unwrap();
                unpack_root(&file, &aside)?;
                crate::tree_digest(&aside).unwrap()
            }
        };
        fetch_image(&archive, &digest, &dest, &served, &|_| {})?;
        Ok(dest)
    }

    #[cfg(unix)]
    #[test]
    fn a_root_keeps_its_absolute_links_and_its_modes() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("./usr/bin/busybox", 'f', "bb"),
            ("./usr/bin/ls", 'l', "/usr/bin/busybox"),
            ("./bin", 'l', "usr/bin"),
            ("./usr/bin/sh", 'h', "usr/bin/busybox"),
        ]);
        let image = fetch(dir.path(), bytes, None).unwrap();
        assert_eq!(
            fs::read_link(image.join("usr/bin/ls")).unwrap(),
            Path::new("/usr/bin/busybox")
        );
        assert_eq!(fs::read_to_string(image.join("usr/bin/sh")).unwrap(), "bb");
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(image.join("usr/bin/busybox"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    /// The pinned image's `/tmp` and `/var/tmp` are sticky (1777), and its digest counts the bit,
    /// so a fetch that dropped it fetched an image that failed its own check.
    #[cfg(unix)]
    #[test]
    fn a_folders_sticky_bit_is_kept_and_set_id_bits_are_not() {
        use std::os::unix::fs::PermissionsExt;
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (name, kind, mode, body) in [
            ("./tmp", tar::EntryType::Directory, 0o1777, ""),
            ("./var/tmp", tar::EntryType::Directory, 0o3777, ""),
            ("./usr/bin/su", tar::EntryType::Regular, 0o4755, "su"),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(kind);
            header.set_mode(mode);
            header.set_size(body.len() as u64);
            builder
                .append_data(&mut header, name, body.as_bytes())
                .unwrap();
        }
        let bytes = builder.into_inner().unwrap().finish().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let image = fetch(dir.path(), bytes, None).unwrap();
        let mode = |path: &str| {
            fs::symlink_metadata(image.join(path))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };
        assert_eq!(mode("tmp"), 0o1777);
        assert_eq!(mode("var/tmp"), 0o1777);
        assert_eq!(mode("usr/bin/su"), 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn an_entry_an_image_may_not_have_is_refused_and_nothing_is_kept() {
        type Entries<'a> = Vec<(&'a str, char, &'a str)>;
        let cases: Vec<(&str, Entries)> = vec![
            ("a link out", vec![("a/l", 'l', "../../etc/passwd")]),
            (
                "written through a link",
                vec![("d", 'l', "/etc"), ("d/x", 'f', "1")],
            ),
            ("twice", vec![("a/x", 'f', "1"), ("a/x", 'f', "2")]),
            ("a hard link to nothing", vec![("a/h", 'h', "a/x")]),
        ];
        for (what, entries) in cases {
            let dir = tempfile::tempdir().unwrap();
            let error = fetch(dir.path(), archive(&entries), Some("0")).unwrap_err();
            assert_eq!(error.code(), "image_invalid", "{what}: {error}");
            assert!(!dir.path().join("images").exists(), "{what}");
        }
        for name in ["a/../../x", "/etc/x"] {
            let dir = tempfile::tempdir().unwrap();
            let error = fetch(dir.path(), raw_archive(name), Some("0")).unwrap_err();
            assert_eq!(error.code(), "image_invalid", "{name}: {error}");
            assert!(!dir.path().join("x").exists());
        }
    }

    /// A tree that is not the pinned one. Unix only: on Windows every tree digest is refused, as the
    /// crate's README says.
    #[cfg(unix)]
    #[test]
    fn a_tree_that_is_not_the_pinned_one_is_a_mismatch_and_nothing_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[("etc/os-release", 'f', "wolfi")]);
        let error = fetch(dir.path(), bytes, Some(&"0".repeat(64))).unwrap_err();
        assert_eq!(error.code(), "image_mismatch");
        assert!(!dir.path().join("images").exists());
    }

    #[test]
    fn an_archive_that_is_not_the_pinned_one_is_a_mismatch_and_nothing_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive(&[("etc/os-release", 'f', "wolfi")]);
        let url = "https://example.org/rootfs.tar.gz".to_string();
        let served = Served(HashMap::from([(url.clone(), bytes)]));
        let archive = Archive {
            url,
            sha256: "1".repeat(64),
        };
        let dest = dir.path().join("images/image");
        let error = fetch_image(&archive, "x", &dest, &served, &|_| {}).unwrap_err();
        assert_eq!(error.code(), "image_mismatch");
        assert!(!dest.exists());
    }

    #[test]
    fn a_failed_download_is_its_own_error() {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive {
            url: "https://example.org/none.tar.gz".to_string(),
            sha256: "1".repeat(64),
        };
        let dest = dir.path().join("images/image");
        let error =
            fetch_image(&archive, "x", &dest, &Served(HashMap::new()), &|_| {}).unwrap_err();
        assert_eq!(error.code(), "image_fetch_failed");
        assert!(!dir.path().join("images").exists());
    }

    #[test]
    fn every_code_is_listed_once() {
        let mut codes = FetchError::CODES.to_vec();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), FetchError::CODES.len());
    }
}

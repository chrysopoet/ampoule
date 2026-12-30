//! The root a first install of the userland runs in, on a machine that has no userland pack yet
//! (ADR n5rb). The userland's script needs a shell and the commands in [`crate::TOOLS`], which the
//! set itself gives, so the root is the set's own packages unpacked as `apk` would place their
//! files, built on the host as a carboy image: no guest image and no program in a world.
//!
//! Each package file is fetched through the caller's [`Fetch`], checked against its pinned
//! SHA-256 before anything of it is read, and its data unpacked: folders, files, symlinks and
//! hard links (a hard link is a file with the same bytes), each with its mode. `apk`'s control
//! files (`.PKGINFO`, `.SIGN.*` and the other names at the top that start with a dot) are left
//! out, and no package script runs, as the install itself runs none. A path through a symlink
//! (Wolfi's `bin` to `usr/bin`) lands where the link points. Two packages that place a file at
//! one path leave the later one's, as the set is pinned whole. A file where a folder is, or a
//! folder where a file is, is [`BootstrapError::Malformed`].
//!
//! The root also holds each package file as fetched, in [`HELD`], so the first install takes the
//! files from there and fetches nothing a second time.
//!
//! Once a userland pack is kept, it is a root for every plan, the userland's own included, so a
//! machine needs this root once.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use belljar_image::build::{Source, SourceEntry, SourceError, SourceErrorKind, SourceFile};
use belljar_image::Kind;
use sha2::{Digest, Sha256};

use super::{Package, BOOT, HELD, PACKAGES, REPOSITORY};

/// Fetches a file by its URL. The caller gives it: potion has no network of its own.
pub trait Fetch: Sync {
    /// The file's bytes, or [`FetchFailed`]: the root is not made either way the fetch fails, so a
    /// caller has one case to act on.
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchFailed>;
}

/// A fetch that gave no file. Its `detail` is for a log; nothing decides on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchFailed {
    /// What happened, in the fetcher's words.
    pub detail: String,
}

/// Why the root could not be made. Callers match the variant or [`BootstrapError::code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootstrapError {
    /// The set is not pinned for this architecture.
    UnsupportedArch,
    /// A file could not be fetched.
    Fetch {
        /// Its URL.
        url: String,
        /// The fetcher's words, for a log.
        detail: String,
    },
    /// A file's SHA-256 is not its pin. Nothing of it was read.
    Mismatch {
        /// Its URL.
        url: String,
    },
    /// A file is not a package `apk` could install, or its entries do not fit the others'.
    Malformed {
        /// Its URL.
        url: String,
        /// What is wrong, for a log.
        detail: String,
    },
    /// The image or its work file could not be written.
    Io {
        /// What happened, for a log.
        detail: String,
    },
}

impl BootstrapError {
    /// The error's constant identity.
    pub fn code(&self) -> &'static str {
        match self {
            BootstrapError::UnsupportedArch => "bootstrap_unsupported_arch",
            BootstrapError::Fetch { .. } => "bootstrap_fetch_failed",
            BootstrapError::Mismatch { .. } => "bootstrap_mismatch",
            BootstrapError::Malformed { .. } => "bootstrap_malformed",
            BootstrapError::Io { .. } => "bootstrap_io",
        }
    }
}

impl std::fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BootstrapError::UnsupportedArch => {
                write!(f, "the userland is not pinned for this architecture")
            }
            BootstrapError::Fetch { url, detail } => {
                write!(f, "{url} could not be fetched: {detail}")
            }
            BootstrapError::Mismatch { url } => write!(f, "{url} differs from its pin"),
            BootstrapError::Malformed { url, detail } => {
                write!(f, "{url} is not a package that fits: {detail}")
            }
            BootstrapError::Io { detail } => {
                write!(f, "the bootstrap root could not be written: {detail}")
            }
        }
    }
}

impl std::error::Error for BootstrapError {}

/// The root image made by [`write_image`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// The image's carboy root digest.
    pub digest: [u8; 32],
    /// Its entries, the root folder included.
    pub entries: u32,
}

/// The URL of a package's file for `arch` in Wolfi's repository: `REPOSITORY/ARCH/NAME-VERSION.apk`.
pub fn url(package: &Package, arch: &str) -> String {
    format!(
        "{REPOSITORY}/{arch}/{}-{}.apk",
        package.name, package.version
    )
}

/// The packages a first install's root is made of: the set ([`PACKAGES`]), then each boot file
/// ([`BOOT`]) the set does not hold, `apk` itself among them. Their root holds every file the
/// userland's plan reads, so the install world fetches nothing.
pub fn root_packages() -> Vec<Package> {
    let mut packages = PACKAGES.to_vec();
    packages.extend(BOOT.iter().filter(|b| !PACKAGES.contains(b)));
    packages
}

/// Writes the root of `packages` (the set is [`crate::PACKAGES`], and [`root_packages`] adds the
/// boot files) for `arch` as a carboy image at `image`, fetching each package through `fetch`,
/// and gives its digest. Each package file is also kept in the image as fetched, in [`HELD`] as
/// `NAME-VERSION.apk` with mode 0644, where the userland's plan takes it instead of fetching it.
/// The image is written
/// beside a work file, `image` with `.partial` added, which holds the files' bytes while they are
/// gathered and is removed whether it succeeds or not; a failure leaves no image.
pub fn write_image(
    packages: &[Package],
    arch: &str,
    fetch: &dyn Fetch,
    image: &Path,
) -> Result<Root, BootstrapError> {
    if packages.iter().any(|p| p.sha256(arch).is_none()) {
        return Err(BootstrapError::UnsupportedArch);
    }
    let mut work = image.as_os_str().to_owned();
    work.push(".partial");
    let work = PathBuf::from(work);
    let result = gather_and_write(packages, arch, fetch, image, &work);
    let _ = std::fs::remove_file(&work);
    result
}

fn gather_and_write(
    packages: &[Package],
    arch: &str,
    fetch: &dyn Fetch,
    image: &Path,
    work: &Path,
) -> Result<Root, BootstrapError> {
    let io = |e: std::io::Error| BootstrapError::Io {
        detail: e.to_string(),
    };
    let mut tree = Tree::new(File::create(work).map_err(io)?, work.to_path_buf());
    let mut held = Vec::with_capacity(packages.len());
    for package in packages {
        let url = url(package, arch);
        let bytes = fetch.fetch(&url).map_err(|e| BootstrapError::Fetch {
            url: url.clone(),
            detail: e.detail,
        })?;
        if hex(&Sha256::digest(&bytes)) != package.sha256(arch).unwrap_or_default() {
            return Err(BootstrapError::Mismatch { url });
        }
        tree.unpack(&bytes).map_err(|e| unpack_error(&url, e))?;
        let file = tree.keep(&bytes).map_err(io)?;
        held.push((package, file, url));
    }
    // The files go in after every package's data, so no package's entry takes their place.
    let folder = HELD.trim_start_matches('/');
    for (package, file, url) in held {
        let path = format!("{folder}/{}-{}.apk", package.name, package.version);
        let at = tree
            .place(path.as_bytes())
            .map_err(|e| unpack_error(&url, e))?;
        tree.put(at, file).map_err(|e| unpack_error(&url, e))?;
    }
    tree.blob.flush().map_err(io)?;
    let made = belljar_layer::snapshot(&tree, image).map_err(|e| BootstrapError::Io {
        detail: e.to_string(),
    })?;
    Ok(Root {
        digest: made.digest,
        entries: made.entries,
    })
}

fn unpack_error(url: &str, error: Unpack) -> BootstrapError {
    match error {
        Unpack::Malformed(detail) => BootstrapError::Malformed {
            url: url.to_string(),
            detail,
        },
        Unpack::Io(e) => BootstrapError::Io {
            detail: e.to_string(),
        },
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What an entry of the tree is. A file's bytes are a range of the work file.
#[derive(Debug, Clone)]
enum Node {
    Folder(u32),
    File { mode: u32, at: u64, len: u64 },
    Symlink(Vec<u8>),
}

enum Unpack {
    Malformed(String),
    Io(std::io::Error),
}

/// The packages' files as `apk` places them, with their bytes in the work file.
struct Tree {
    nodes: BTreeMap<Vec<u8>, Node>,
    blob: File,
    blob_path: PathBuf,
    written: u64,
}

impl Tree {
    fn new(blob: File, blob_path: PathBuf) -> Tree {
        Tree {
            nodes: BTreeMap::new(),
            blob,
            blob_path,
            written: 0,
        }
    }

    /// Adds the data of one package: its gzip members read as one tar stream.
    fn unpack(&mut self, apk: &[u8]) -> Result<(), Unpack> {
        let malformed = |e: std::io::Error| Unpack::Malformed(e.to_string());
        let mut archive = tar::Archive::new(flate2::read::MultiGzDecoder::new(apk));
        for entry in archive.entries().map_err(malformed)? {
            let mut entry = entry.map_err(malformed)?;
            let raw = entry.path_bytes().into_owned();
            let path = normalise(&raw);
            if path.is_empty() || (path[0] == b'.' && !path.contains(&b'/')) {
                continue;
            }
            let mode = entry.header().mode().map_err(malformed)? & 0o7777;
            let kind = entry.header().entry_type();
            let at = self.place(&path)?;
            if kind.is_dir() {
                match self.nodes.get(&at) {
                    None | Some(Node::Folder(_)) => {
                        self.nodes.insert(at, Node::Folder(mode));
                    }
                    Some(_) => return Err(conflict(&at)),
                }
            } else if kind.is_symlink() {
                let target = entry
                    .link_name_bytes()
                    .ok_or_else(|| Unpack::Malformed(format!("{} has no target", show(&path))))?
                    .into_owned();
                self.put(at, Node::Symlink(target))?;
            } else if kind.is_hard_link() {
                let target = entry
                    .link_name_bytes()
                    .ok_or_else(|| Unpack::Malformed(format!("{} has no target", show(&path))))?
                    .into_owned();
                let source = self.place(&normalise(&target))?;
                match self.nodes.get(&source) {
                    Some(Node::File { at: from, len, .. }) => {
                        let (from, len) = (*from, *len);
                        self.put(
                            at,
                            Node::File {
                                mode,
                                at: from,
                                len,
                            },
                        )?;
                    }
                    _ => {
                        return Err(Unpack::Malformed(format!(
                            "{} links to {}, which is no file",
                            show(&path),
                            show(&target)
                        )))
                    }
                }
            } else if kind.is_file() {
                let start = self.written;
                let len = std::io::copy(&mut entry, &mut self.blob).map_err(Unpack::Io)?;
                self.written += len;
                self.put(
                    at,
                    Node::File {
                        mode,
                        at: start,
                        len,
                    },
                )?;
            } else {
                return Err(Unpack::Malformed(format!(
                    "{} is of a kind the root does not hold",
                    show(&path)
                )));
            }
        }
        Ok(())
    }

    /// Where `path` lands: each folder on the way made if missing, and each symlink on the way
    /// followed, as unpacking onto a file system would. The last component is not followed.
    fn place(&mut self, path: &[u8]) -> Result<Vec<u8>, Unpack> {
        let mut parts: Vec<Vec<u8>> = path.split(|b| *b == b'/').map(<[u8]>::to_vec).collect();
        let mut done: Vec<Vec<u8>> = Vec::new();
        let mut follows = 0;
        while parts.len() > 1 {
            let part = parts.remove(0);
            match part.as_slice() {
                b"" | b"." => continue,
                b".." => {
                    done.pop();
                    continue;
                }
                _ => {}
            }
            done.push(part);
            let here = done.join(&b'/');
            match self.nodes.get(&here).cloned() {
                None => {
                    self.nodes.insert(here, Node::Folder(0o755));
                }
                Some(Node::Folder(_)) => {}
                Some(Node::Symlink(target)) => {
                    follows += 1;
                    if follows > 40 {
                        return Err(Unpack::Malformed(format!("{} loops", show(path))));
                    }
                    done.pop();
                    if target.first() == Some(&b'/') {
                        done.clear();
                    }
                    let mut next: Vec<Vec<u8>> =
                        target.split(|b| *b == b'/').map(<[u8]>::to_vec).collect();
                    next.append(&mut parts);
                    parts = next;
                }
                Some(Node::File { .. }) => return Err(conflict(&here)),
            }
        }
        done.extend(parts.into_iter().filter(|p| !p.is_empty() && p != b"."));
        Ok(done.join(&b'/'))
    }

    /// Writes a package file as fetched to the work file, as a file of mode 0644 not yet placed.
    fn keep(&mut self, bytes: &[u8]) -> std::io::Result<Node> {
        let at = self.written;
        self.blob.write_all(bytes)?;
        self.written += bytes.len() as u64;
        Ok(Node::File {
            mode: 0o644,
            at,
            len: bytes.len() as u64,
        })
    }

    fn put(&mut self, at: Vec<u8>, node: Node) -> Result<(), Unpack> {
        if let Some(Node::Folder(_)) = self.nodes.get(&at) {
            return Err(conflict(&at));
        }
        self.nodes.insert(at, node);
        Ok(())
    }

    fn not_found() -> SourceError {
        SourceError {
            kind: SourceErrorKind::NotFound,
            detail: "not in the bootstrap root".to_string(),
        }
    }
}

fn conflict(path: &[u8]) -> Unpack {
    Unpack::Malformed(format!(
        "{} is a file in one package and a folder in another",
        show(path)
    ))
}

fn show(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// A tar path relative to the root: no leading `./` or `/`, no trailing `/`.
fn normalise(raw: &[u8]) -> Vec<u8> {
    let mut path = raw;
    loop {
        if let Some(rest) = path.strip_prefix(b"./") {
            path = rest;
        } else if let Some(rest) = path.strip_prefix(b"/") {
            path = rest;
        } else {
            break;
        }
    }
    while let Some(rest) = path.strip_suffix(b"/") {
        path = rest;
    }
    if path == b"." {
        return Vec::new();
    }
    path.to_vec()
}

struct BlobFile {
    file: std::io::Take<File>,
}

impl SourceFile for BlobFile {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, SourceError> {
        self.file.read(buf).map_err(|e| SourceError {
            kind: SourceErrorKind::Io,
            detail: e.to_string(),
        })
    }
}

impl Source for Tree {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        if !path.is_empty() && !matches!(self.nodes.get(path), Some(Node::Folder(_))) {
            return Err(Tree::not_found());
        }
        let prefix: Vec<u8> = if path.is_empty() {
            Vec::new()
        } else {
            [path, b"/"].concat()
        };
        let mut found = Vec::new();
        for (full, node) in self.nodes.range(prefix.clone()..) {
            let Some(rest) = full.strip_prefix(prefix.as_slice()) else {
                break;
            };
            if rest.is_empty() || rest.contains(&b'/') {
                continue;
            }
            let (kind, mode, size) = match node {
                Node::Folder(mode) => (Kind::Folder, *mode, 0),
                Node::File { mode, len, .. } => (Kind::File, *mode, *len),
                Node::Symlink(target) => (Kind::Symlink, 0o777, target.len() as u64),
            };
            found.push(SourceEntry {
                name: rest.to_vec(),
                kind: Some(kind),
                mode,
                size,
                modified: (0, 0),
                changed: (0, 0),
                inode: 0,
            });
        }
        Ok(found)
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        let Some(Node::File { at, len, .. }) = self.nodes.get(path) else {
            return Err(Tree::not_found());
        };
        let io = |e: std::io::Error| SourceError {
            kind: SourceErrorKind::Io,
            detail: e.to_string(),
        };
        let mut file = File::open(&self.blob_path).map_err(io)?;
        file.seek(SeekFrom::Start(*at)).map_err(io)?;
        Ok(Box::new(BlobFile {
            file: file.take(*len),
        }))
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        match self.nodes.get(path) {
            Some(Node::Symlink(target)) => Ok(target.clone()),
            _ => Err(Tree::not_found()),
        }
    }
}

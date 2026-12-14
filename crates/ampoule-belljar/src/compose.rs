//! The world's image: its root folder with each grant's folder at its guest path, as one carboy
//! [`Source`], which carboy packs into the one image a belljar world maps (ADR nbn5).

use std::path::{Path, PathBuf};

use carboy::build::{Source, SourceEntry, SourceError, SourceErrorKind, SourceFile};
use carboy::Kind;
use carboy_walk::DirSource;

/// A host folder at a path of the world, given without its leading `/`, such as `work`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The world's path, normalised, without the leading `/`; never empty.
    pub at: Vec<u8>,
    /// The host folder.
    pub host: PathBuf,
}

impl Place {
    /// A place for a guest path such as `/work`, which the core's rules have already checked.
    pub fn new(guest: &str, host: impl Into<PathBuf>) -> Place {
        Place {
            at: guest.trim_start_matches('/').as_bytes().to_vec(),
            host: host.into(),
        }
    }
}

/// The root folder, and the places over it: what a world's programs see.
pub struct Composed {
    root: DirSource,
    places: Vec<(Place, DirSource)>,
}

/// Whether `path` is `place` or lies under it; gives the rest of the path inside it.
fn inside<'p>(path: &'p [u8], place: &[u8]) -> Option<&'p [u8]> {
    if path == place {
        Some(b"")
    } else if path.len() > place.len() && path.starts_with(place) && path[place.len()] == b'/' {
        Some(&path[place.len() + 1..])
    } else {
        None
    }
}

/// The folder that holds `path`, and its last name.
fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|b| *b == b'/') {
        Some(at) => (&path[..at], &path[at + 1..]),
        None => (b"", path),
    }
}

fn folder_entry(name: &[u8], host: Option<&Path>) -> SourceEntry {
    let meta = host.and_then(|path| std::fs::metadata(path).ok());
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
        .unwrap_or((0, 0));
    SourceEntry {
        name: name.to_vec(),
        kind: Some(Kind::Folder),
        mode: mode_of(meta.as_ref()),
        size: 0,
        modified,
        changed: (0, 0),
        inode: 0,
    }
}

#[cfg(unix)]
fn mode_of(meta: Option<&std::fs::Metadata>) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(0o755)
}

#[cfg(not(unix))]
fn mode_of(_meta: Option<&std::fs::Metadata>) -> u32 {
    0o755
}

impl Composed {
    /// The root folder `root` with each of `places` over it. A place under another lies in it.
    pub fn new(root: impl Into<PathBuf>, places: Vec<Place>) -> Composed {
        let mut places: Vec<(Place, DirSource)> = places
            .into_iter()
            .map(|place| {
                let source = DirSource::new(place.host.clone());
                (place, source)
            })
            .collect();
        // The deepest place first, so a path finds the place nearest to it.
        places.sort_by_key(|(place, _)| std::cmp::Reverse(place.at.len()));
        Composed {
            root: DirSource::new(root.into()),
            places,
        }
    }

    /// The source that holds `path`, and the path inside it.
    fn route<'p>(&self, path: &'p [u8]) -> (&DirSource, &'p [u8]) {
        for (place, source) in &self.places {
            if let Some(rest) = inside(path, &place.at) {
                return (source, rest);
            }
        }
        (&self.root, path)
    }

    /// Whether `path` is a folder on the way to a place, above it.
    fn leads_to_a_place(&self, path: &[u8]) -> bool {
        self.places.iter().any(|(place, _)| {
            path.is_empty()
                || (place.at.len() > path.len()
                    && place.at.starts_with(path)
                    && place.at[path.len()] == b'/')
        })
    }
}

impl Source for Composed {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        let (source, rest) = self.route(path);
        let mut entries = match source.list(rest) {
            Ok(entries) => entries,
            // A folder on the way to a place that the root does not have is made, empty.
            Err(_) if self.leads_to_a_place(path) => vec![],
            Err(error) => return Err(error),
        };
        // Each place, and each folder on the way to one, whose folder is `path`, over what is there.
        for (place, _) in &self.places {
            let mut at: &[u8] = &place.at;
            loop {
                let (parent, name) = split(at);
                if parent == path {
                    let host = (at == place.at.as_slice()).then_some(place.host.as_path());
                    let keep = host.is_none()
                        && entries
                            .iter()
                            .any(|e| e.name == name && e.kind == Some(Kind::Folder));
                    if !keep {
                        entries.retain(|e| e.name != name);
                        entries.push(folder_entry(name, host));
                    }
                    break;
                }
                if parent.is_empty() {
                    break;
                }
                at = parent;
            }
        }
        Ok(entries)
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        let (source, rest) = self.route(path);
        source.open(rest)
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        let (source, rest) = self.route(path);
        if rest.is_empty() && !std::ptr::eq(source, &self.root) {
            return Err(SourceError {
                kind: SourceErrorKind::NotFound,
                detail: "a place is a folder".into(),
            });
        }
        source.read_link(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn image_of(composed: &Composed, dir: &Path) -> carboy_fs::MappedImage {
        let path = dir.join("world.img");
        carboy_fs::snapshot(composed, &path).unwrap();
        carboy_fs::MappedImage::open(&path).unwrap()
    }

    fn read(image: &carboy::Image<'_>, path: &[u8]) -> Option<Vec<u8>> {
        let entry = image.find(path).unwrap()?;
        Some(image.content(&entry).unwrap().to_vec())
    }

    #[test]
    fn each_grant_is_packed_at_its_guest_path_over_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let (root, work, rust) = (
            dir.path().join("root"),
            dir.path().join("work"),
            dir.path().join("rust"),
        );
        fs::create_dir_all(root.join("work")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/sh"), "shell").unwrap();
        fs::write(root.join("work/hidden.txt"), "the root's").unwrap();
        fs::write(root.join("toolchains"), "a file where a folder goes").unwrap();
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/main.rs"), "fn main() {}").unwrap();
        fs::create_dir_all(rust.join("bin")).unwrap();
        fs::write(rust.join("bin/cargo"), "cargo").unwrap();
        let composed = Composed::new(
            &root,
            vec![
                Place::new("/work", &work),
                Place::new("/toolchains/rust", &rust),
            ],
        );
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&composed, &out);
        let image = mapped.image();
        assert_eq!(read(&image, b"bin/sh").as_deref(), Some(&b"shell"[..]));
        assert_eq!(
            read(&image, b"work/src/main.rs").as_deref(),
            Some(&b"fn main() {}"[..])
        );
        assert_eq!(
            read(&image, b"toolchains/rust/bin/cargo").as_deref(),
            Some(&b"cargo"[..])
        );
        // The grant is over what the root has at its path, and a folder on the way to one is made
        // over a file of the root.
        assert!(image.find(b"work/hidden.txt").unwrap().is_none());
        let toolchains = image.find(b"toolchains").unwrap().unwrap();
        assert_eq!(toolchains.kind(), Kind::Folder);
    }

    #[test]
    fn a_world_with_no_grant_is_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/hostname"), "world").unwrap();
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&Composed::new(&root, vec![]), &out);
        let image = mapped.image();
        assert_eq!(
            read(&image, b"etc/hostname").as_deref(),
            Some(&b"world"[..])
        );
        let digest = carboy::build::digest(&DirSource::new(&root)).unwrap();
        assert_eq!(
            image.digest(),
            digest,
            "the same digest as the folder alone"
        );
    }
}

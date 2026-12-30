//! A seed's image (ADR zkbg): what a guest sees at one path of a layer's upper folder, written
//! as one carboy image, which a later session shows at that path, read only.
//!
//! The image holds files, folders and links, each link with its target as written: no link is
//! followed, and no device, pipe or socket is kept. A whiteout is no entry, and a mode the guest
//! set is the one kept (`ampoule_upper`).

use std::path::{Path, PathBuf};

use belljar_image::build::{Source, SourceEntry, SourceError, SourceErrorKind, SourceFile};
use belljar_image::Kind;

use ampoule_sandbox::{is_seed_path, Error, PolicyProblem};

use crate::compose::OverlaySource;

/// What [`write_seed`] wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WrittenSeed {
    /// The image's length in bytes.
    pub bytes: u64,
    /// Each path of `only` that the guest is not shown, in the order given: nothing is there, or
    /// a folder on the way to it is not one.
    pub missing: Vec<String>,
}

/// Writes the image of what a guest sees at `path` of the upper folder `upper`, relative names
/// joined by `/`, at `image`, atomically. With paths in `only`, relative to `path`, the image
/// holds only those and the folders on the way to them; a path of `only` the guest is not shown
/// is listed in [`WrittenSeed::missing`].
///
/// Refused with [`Error::SeedSourceMissing`] when the upper folder holds no folder at `path`, or
/// a link or a file on the way to it, and with [`PolicyProblem::BadSeedPath`] for a path that is
/// not relative. The caller holds the copy against every session while this reads it.
pub fn write_seed(
    upper: &Path,
    path: &str,
    only: &[String],
    image: &Path,
) -> Result<WrittenSeed, Error> {
    for named in std::iter::once(path).chain(only.iter().map(String::as_str)) {
        if !is_seed_path(named) {
            return Err(Error::PolicyInvalid(PolicyProblem::BadSeedPath(
                named.to_string(),
            )));
        }
    }
    let folder = seed_source(upper, path)?;
    let view = OverlaySource::over(Box::new(Nothing), &folder);
    let mut missing = vec![];
    let mut kept = vec![];
    for sub in only {
        if shown(&view, sub)? {
            kept.push(sub.as_bytes().to_vec());
        } else {
            missing.push(sub.clone());
        }
    }
    let source = Only {
        inner: view,
        kept: (!only.is_empty()).then_some(kept),
    };
    let made = belljar_layer::snapshot(&source, image)
        .map_err(|error| Error::WorkspaceFailed(std::io::Error::other(error.to_string())))?;
    Ok(WrittenSeed {
        bytes: made.len,
        missing,
    })
}

/// The folder at `path` of `upper`, every folder on the way a folder of the layer, never a link.
fn seed_source(upper: &Path, path: &str) -> Result<PathBuf, Error> {
    let missing = || Error::SeedSourceMissing {
        path: path.to_string(),
    };
    let mut host = upper.to_path_buf();
    for part in path.split('/') {
        host.push(part);
        match ampoule_upper::classify(&host) {
            Ok(Some((ampoule_upper::Upper::Directory { .. }, meta))) if meta.is_dir() => {}
            Ok(_) => return Err(missing()),
            Err(error) => return Err(Error::WorkspaceFailed(error)),
        }
    }
    Ok(host)
}

/// Whether the guest is shown something at `sub` of `view`: a file, a folder or a link, with a
/// folder at each step on the way.
fn shown(view: &dyn Source, sub: &str) -> Result<bool, Error> {
    let parts: Vec<&str> = sub.split('/').collect();
    let mut at: Vec<u8> = vec![];
    for (n, part) in parts.iter().enumerate() {
        let entries = match view.list(&at) {
            Ok(entries) => entries,
            Err(error) if error.kind == SourceErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(Error::WorkspaceFailed(std::io::Error::other(error.detail))),
        };
        let Some(entry) = entries.iter().find(|e| e.name == part.as_bytes()) else {
            return Ok(false);
        };
        let last = n + 1 == parts.len();
        match entry.kind {
            Some(Kind::Folder) => {}
            Some(Kind::File | Kind::Symlink) if last => {}
            _ => return Ok(false),
        }
        at = joined(&at, part.as_bytes());
    }
    Ok(true)
}

fn joined(path: &[u8], name: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        name.to_vec()
    } else {
        [path, b"/", name].concat()
    }
}

fn not_found() -> SourceError {
    SourceError {
        kind: SourceErrorKind::NotFound,
        detail: "not in the seed".into(),
    }
}

/// A lower source with nothing in it: a seed is what the layer holds, alone.
struct Nothing;

impl Source for Nothing {
    fn list(&self, _path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        Err(not_found())
    }

    fn open(&self, _path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        Err(not_found())
    }

    fn read_link(&self, _path: &[u8]) -> Result<Vec<u8>, SourceError> {
        Err(not_found())
    }
}

/// `inner` with only the paths `kept` and what is under them, and the folders on the way to them;
/// every path when `kept` is `None`. A pipe or a socket is never shown.
struct Only {
    inner: OverlaySource,
    kept: Option<Vec<Vec<u8>>>,
}

/// Whether `path` is `top` or under it; every path is under the root, the empty path.
fn at_or_under(path: &[u8], top: &[u8]) -> bool {
    top.is_empty()
        || path == top
        || (path.len() > top.len() && path.starts_with(top) && path[top.len()] == b'/')
}

fn plain(entry: &SourceEntry) -> bool {
    matches!(entry.kind, Some(Kind::File | Kind::Folder | Kind::Symlink))
}

impl Only {
    /// Whether `path` is a kept path or under one.
    fn within(&self, path: &[u8]) -> bool {
        match &self.kept {
            None => true,
            Some(kept) => kept.iter().any(|top| at_or_under(path, top)),
        }
    }

    /// Whether `path` is a folder on the way to a kept path.
    fn leads_to(&self, path: &[u8]) -> bool {
        match &self.kept {
            None => true,
            Some(kept) => kept.iter().any(|top| at_or_under(top, path)),
        }
    }
}

impl Source for Only {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        if self.within(path) {
            let mut entries = self.inner.list(path)?;
            entries.retain(plain);
            Ok(entries)
        } else if self.leads_to(path) {
            let mut entries = self.inner.list(path)?;
            entries.retain(|entry| {
                let child = joined(path, &entry.name);
                plain(entry)
                    && (self.within(&child)
                        || (entry.kind == Some(Kind::Folder) && self.leads_to(&child)))
            });
            Ok(entries)
        } else {
            Err(not_found())
        }
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        if self.within(path) {
            self.inner.open(path)
        } else {
            Err(not_found())
        }
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        if self.within(path) {
            self.inner.read_link(path)
        } else {
            Err(not_found())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// Every path of `image` under its root, with its kind, in path order.
    fn paths(image: &belljar_image::Image<'_>) -> Vec<(String, Kind)> {
        let mut found = vec![];
        let mut folders = vec![image.root().unwrap()];
        while let Some(folder) = folders.pop() {
            for child in image.list(&folder).unwrap() {
                let child = child.unwrap();
                found.push((
                    String::from_utf8(child.path().to_vec()).unwrap(),
                    child.kind(),
                ));
                if child.kind() == Kind::Folder {
                    folders.push(child);
                }
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn mkfifo(path: &Path) {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a valid NUL-terminated path for the length of the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o644) }, 0);
    }

    /// An upper folder with a seed's folder at `cache`, holding files, a link to a file outside,
    /// a link to a folder outside and a pipe; the outside folder holds a secret.
    fn upper_with_cache() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (upper, outside) = (dir.path().join("upper"), dir.path().join("outside"));
        let cache = upper.join("cache");
        fs::create_dir_all(cache.join("keep/sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret"), "SECRET").unwrap();
        fs::write(cache.join("keep/a.txt"), "a").unwrap();
        fs::write(cache.join("keep/sub/b.txt"), "b").unwrap();
        fs::write(cache.join("drop.txt"), "dropped").unwrap();
        symlink(outside.join("secret"), cache.join("link")).unwrap();
        symlink(&outside, cache.join("linkdir")).unwrap();
        mkfifo(&cache.join("keep/pipe"));
        (dir, upper)
    }

    #[test]
    fn seed_make_holds_only_the_named_paths_and_follows_no_link() {
        let (dir, upper) = upper_with_cache();
        let out = dir.path().join("seed.img");
        let only = ["keep", "linkdir/secret", "nope", "link"].map(String::from);
        let written = write_seed(&upper, "cache", &only, &out).unwrap();
        assert_eq!(written.missing, ["linkdir/secret", "nope"]);
        assert_eq!(written.bytes, fs::metadata(&out).unwrap().len());
        let mapped = belljar_layer::MappedImage::open(&out).unwrap();
        let image = mapped.image();
        assert_eq!(
            paths(&image),
            [
                ("keep".to_string(), Kind::Folder),
                ("keep/a.txt".to_string(), Kind::File),
                ("keep/sub".to_string(), Kind::Folder),
                ("keep/sub/b.txt".to_string(), Kind::File),
                ("link".to_string(), Kind::Symlink),
            ]
        );
        let link = image.find(b"link").unwrap().unwrap();
        let target = dir.path().join("outside/secret");
        assert_eq!(
            image.link_target(&link).unwrap(),
            target.as_os_str().as_encoded_bytes()
        );
        let bytes = fs::read(&out).unwrap();
        let followed = bytes.windows(6).any(|w| w == b"SECRET");
        assert!(!followed, "a link was followed");
    }

    #[test]
    fn a_seed_of_the_whole_folder_keeps_each_link_as_a_link_and_no_pipe() {
        let (dir, upper) = upper_with_cache();
        let out = dir.path().join("seed.img");
        let written = write_seed(&upper, "cache", &[], &out).unwrap();
        assert!(written.missing.is_empty());
        let mapped = belljar_layer::MappedImage::open(&out).unwrap();
        let found = paths(&mapped.image());
        assert!(found.contains(&("linkdir".to_string(), Kind::Symlink)));
        assert!(found.contains(&("drop.txt".to_string(), Kind::File)));
        assert!(!found.iter().any(|(path, _)| path.starts_with("linkdir/")));
        assert!(!found.iter().any(|(path, _)| path == "keep/pipe"));
        let bytes = fs::read(&out).unwrap();
        let followed = bytes.windows(6).any(|w| w == b"SECRET");
        assert!(!followed, "a link was followed");
    }

    #[test]
    fn a_seed_of_a_path_the_layer_has_no_folder_at_is_refused() {
        let (dir, upper) = upper_with_cache();
        let out = dir.path().join("seed.img");
        for path in ["absent", "cache/drop.txt", "cache/linkdir"] {
            let error = write_seed(&upper, path, &[], &out).err().unwrap();
            assert_eq!(error.code(), ampoule_sandbox::ErrorCode::SeedSourceMissing);
        }
        let error = write_seed(&upper, "../upper", &[], &out).err().unwrap();
        assert_eq!(error.code(), ampoule_sandbox::ErrorCode::PolicyInvalid);
        let only = ["../x".to_string()];
        let error = write_seed(&upper, "cache", &only, &out).err().unwrap();
        assert_eq!(error.code(), ampoule_sandbox::ErrorCode::PolicyInvalid);
        assert!(!out.exists());
    }
}

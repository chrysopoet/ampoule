//! The world's image: its root folder with each grant's folder at its guest path, each disk's
//! carboy image at its own, and a layer's overlay at its target (ADR kk9u), as one carboy
//! [`Source`], which carboy packs into the one image a belljar world maps (ADR nbn5).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use poet_vm_image::build::{
    SharedRef, Source, SourceEntry, SourceError, SourceErrorKind, SourceFile,
};
use poet_vm_image::Kind;
use poet_vm_layer::DirSource;

use poet_sandbox::Unseen;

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

/// A layer's two folders as one: the lower folder under the upper one, read as overlayfs reads
/// them (`ampoule_upper`). An entry of the upper folder hides the lower one at its path, a whiteout
/// hides it and shows nothing, and an opaque folder hides every lower entry under it.
pub struct OverlaySource {
    lower: Box<dyn Source>,
    upper: DirSource,
    upper_root: PathBuf,
    unseen: Option<Arc<Unseen>>,
}

impl OverlaySource {
    /// The folder `lower` under the folder `upper`.
    pub fn new(lower: impl Into<PathBuf>, upper: impl Into<PathBuf>) -> OverlaySource {
        OverlaySource::over(Box::new(DirSource::new(lower.into())), upper)
    }

    /// Any source `lower`, such as a root image, under the folder `upper`. A file the upper folder
    /// does not hide is the lower source's, shared when that one shares it.
    pub fn over(lower: Box<dyn Source>, upper: impl Into<PathBuf>) -> OverlaySource {
        let upper = upper.into();
        OverlaySource {
            lower,
            upper: DirSource::new(upper.clone()),
            upper_root: upper,
            unseen: None,
        }
    }

    /// This, showing nothing of the lower source that `unseen` hides, whose root is the lower
    /// folder. What the upper folder holds is always shown.
    pub fn hiding(mut self, unseen: Arc<Unseen>) -> OverlaySource {
        self.unseen = Some(unseen);
        self
    }

    /// Whether the lower folder `path` is hidden, or is in one that is.
    fn folder_hidden(&self, path: &[u8]) -> bool {
        let Some(unseen) = &self.unseen else {
            return false;
        };
        match std::str::from_utf8(path) {
            Ok(text) if !text.is_empty() => {
                unseen.hides(Path::new(text), poet_sandbox::Kind::Directory)
            }
            _ => false,
        }
    }

    /// Whether the lower entry `name` of the folder `path` is hidden.
    fn hidden(&self, path: &[u8], entry: &SourceEntry) -> bool {
        let (Some(unseen), Some(kind)) = (&self.unseen, entry.kind) else {
            return false;
        };
        let Ok(path) = std::str::from_utf8(&joined(path, &entry.name)).map(PathBuf::from) else {
            return false;
        };
        let kind = match kind {
            Kind::Folder => poet_sandbox::Kind::Directory,
            Kind::Symlink => poet_sandbox::Kind::Symlink,
            _ => poet_sandbox::Kind::File,
        };
        unseen.hides_itself(&path, kind)
    }

    fn upper_path(&self, path: &[u8]) -> Result<PathBuf, SourceError> {
        let text = std::str::from_utf8(path).map_err(|_| SourceError {
            kind: SourceErrorKind::UnsupportedName,
            detail: "a path that is not UTF-8".into(),
        })?;
        Ok(if text.is_empty() {
            self.upper_root.clone()
        } else {
            self.upper_root.join(text)
        })
    }

    /// What the upper folder has at `path`, if anything.
    fn upper_at(&self, path: &[u8]) -> Result<Option<poet_sandbox_upper::Upper>, SourceError> {
        let host = self.upper_path(path)?;
        poet_sandbox_upper::classify(&host)
            .map(|found| found.map(|(kind, _)| kind))
            .map_err(poet_vm_layer::source_error)
    }
}

fn joined(path: &[u8], name: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        name.to_vec()
    } else {
        [path, b"/", name].concat()
    }
}

impl Source for OverlaySource {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        use poet_sandbox_upper::Upper;
        let (mut entries, opaque, in_upper) = match self.upper_at(path)? {
            Some(Upper::Directory { opaque }) => {
                let mut entries = vec![];
                for mut entry in self.upper.list(path)? {
                    let host = self.upper_path(&joined(path, &entry.name))?;
                    match poet_sandbox_upper::classify(&host)
                        .map_err(poet_vm_layer::source_error)?
                    {
                        // A whiteout is no entry, and hides the lower one below.
                        Some((Upper::Whiteout, _)) => entry.kind = None,
                        Some((_, meta)) => {
                            entry.mode = poet_sandbox_upper::guest_permissions(&host, &meta);
                        }
                        None => {}
                    }
                    entries.push(entry);
                }
                (entries, opaque, true)
            }
            // The folder is the lower one's alone.
            None => (vec![], false, false),
            Some(_) => {
                return Err(SourceError {
                    kind: SourceErrorKind::NotFound,
                    detail: "not a folder of the layer".into(),
                })
            }
        };
        // A folder the lower source hides, which the layer made anew, shows none of its lower
        // entries.
        if !opaque && !self.folder_hidden(path) {
            match self.lower.list(path) {
                Ok(lower) => {
                    for entry in lower {
                        if !entries.iter().any(|e| e.name == entry.name)
                            && !self.hidden(path, &entry)
                        {
                            entries.push(entry);
                        }
                    }
                }
                // A folder the run made has no lower one.
                Err(error) if error.kind == SourceErrorKind::NotFound && in_upper => {}
                Err(error) => return Err(error),
            }
        }
        entries.retain(|entry| entry.kind.is_some());
        Ok(entries)
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        match self.upper_at(path)? {
            Some(poet_sandbox_upper::Upper::Whiteout) => Err(not_found()),
            Some(_) => self.upper.open(path),
            None => self.lower.open(path),
        }
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        match self.upper_at(path)? {
            Some(poet_sandbox_upper::Upper::Whiteout) => Err(not_found()),
            Some(_) => self.upper.read_link(path),
            None => self.lower.read_link(path),
        }
    }

    fn shared(&self, path: &[u8]) -> Option<SharedRef> {
        match self.upper_at(path) {
            Ok(None) => self.lower.shared(path),
            _ => None,
        }
    }
}

/// The root folder, and the places over it: what a world's programs see.
pub struct Composed {
    root: Box<dyn Source>,
    places: Vec<Over>,
}

/// One place over the root: where it is, the host folder it is, if it is one, and what it holds.
struct Over {
    at: Vec<u8>,
    host: Option<PathBuf>,
    source: Box<dyn Source>,
}

/// The bytes of a carboy image, such as a file mapped into memory.
pub type ImageBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A carboy image with no base, read as a [`Source`]: a disk's contents, or a root's, in the
/// world's image with no folder written out. With an index, each of its files is that shared
/// image's, so a build given the image at that index keeps its bytes there (carboy's shared
/// images); without one its bytes are copied.
pub struct ImageSource {
    bytes: ImageBytes,
    index: Option<u16>,
}

fn image_error(detail: impl std::fmt::Display) -> SourceError {
    SourceError {
        kind: SourceErrorKind::Io,
        detail: format!("the disk's image: {detail}"),
    }
}

fn not_found() -> SourceError {
    SourceError {
        kind: SourceErrorKind::NotFound,
        detail: "not in the disk's image".into(),
    }
}

impl ImageSource {
    /// The image whose bytes are `bytes`. It is opened at each read, which checks only its header.
    pub fn new(bytes: ImageBytes) -> Result<ImageSource, SourceError> {
        poet_vm_image::Image::open((*bytes).as_ref()).map_err(image_error)?;
        Ok(ImageSource { bytes, index: None })
    }

    /// This image, given to the build as its shared image of index `index`.
    pub fn shared_as(mut self, index: u16) -> ImageSource {
        self.index = Some(index);
        self
    }

    fn image(&self) -> poet_vm_image::Image<'_> {
        poet_vm_image::Image::open((*self.bytes).as_ref()).expect("checked when made")
    }

    fn entry<'i>(
        image: &poet_vm_image::Image<'i>,
        path: &[u8],
    ) -> Result<poet_vm_image::Entry<'i>, SourceError> {
        let found = if path.is_empty() {
            image.root().map(Some)
        } else {
            image.find(path)
        };
        found.map_err(image_error)?.ok_or_else(not_found)
    }
}

/// A file of an [`ImageSource`], read from where it is in the image.
struct ImageFile<'i> {
    bytes: &'i [u8],
}

impl SourceFile for ImageFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, SourceError> {
        let n = buf.len().min(self.bytes.len());
        buf[..n].copy_from_slice(&self.bytes[..n]);
        self.bytes = &self.bytes[n..];
        Ok(n)
    }
}

impl Source for ImageSource {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        let image = self.image();
        let folder = ImageSource::entry(&image, path)?;
        image
            .list(&folder)
            .map_err(image_error)?
            .map(|child| {
                let child = child.map_err(image_error)?;
                Ok(SourceEntry {
                    name: child.name().to_vec(),
                    kind: Some(child.kind()),
                    mode: child.mode(),
                    size: child.size(),
                    modified: child.modified(),
                    changed: (0, 0),
                    inode: 0,
                })
            })
            .collect()
    }

    fn open(&self, path: &[u8]) -> Result<Box<dyn SourceFile + '_>, SourceError> {
        let image = self.image();
        let entry = ImageSource::entry(&image, path)?;
        let bytes = image.content(&entry).map_err(image_error)?;
        Ok(Box::new(ImageFile { bytes }))
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        let image = self.image();
        let entry = ImageSource::entry(&image, path)?;
        Ok(image.link_target(&entry).map_err(image_error)?.to_vec())
    }

    fn shared(&self, path: &[u8]) -> Option<SharedRef> {
        let index = self.index?;
        let image = self.image();
        let entry = ImageSource::entry(&image, path).ok()?;
        (entry.kind() == Kind::File).then_some(SharedRef {
            image: index,
            number: entry.number(),
        })
    }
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
        Composed::over_source(Box::new(DirSource::new(root.into())), places)
    }

    /// The root folder `root` as the upper folder of the root image `image`, in overlayfs's form,
    /// with each of `places` over them.
    pub fn over_image(
        root: impl Into<PathBuf>,
        image: ImageSource,
        places: Vec<Place>,
    ) -> Composed {
        Composed::over_source(Box::new(OverlaySource::over(Box::new(image), root)), places)
    }

    fn over_source(root: Box<dyn Source>, places: Vec<Place>) -> Composed {
        let mut composed = Composed {
            root,
            places: vec![],
        };
        for place in places {
            let source = Box::new(DirSource::new(place.host.clone()));
            composed.add(place.at, Some(place.host), source);
        }
        composed
    }

    /// This, with the image `image` at the guest path `guest`, which the core's rules have already
    /// checked: a disk.
    pub fn with_image(mut self, guest: &str, image: ImageSource) -> Composed {
        let at = guest.trim_start_matches('/').as_bytes().to_vec();
        self.add(at, None, Box::new(image));
        self
    }

    /// This, with a layer's `overlay` at the guest path `guest`, which the core's rules have
    /// already checked; `lower` gives the folder's own times and mode.
    pub fn with_overlay(mut self, guest: &str, lower: &Path, overlay: OverlaySource) -> Composed {
        let at = guest.trim_start_matches('/').as_bytes().to_vec();
        self.add(at, Some(lower.to_path_buf()), Box::new(overlay));
        self
    }

    /// This, with a seed at the guest path `guest`, under a layer's overlay: `seed` is the seed's
    /// image under its folder `folder` in the overlay's upper folder, which gives the folder's
    /// own times and mode.
    pub fn with_seed(mut self, guest: &str, folder: &Path, seed: OverlaySource) -> Composed {
        let at = guest.trim_start_matches('/').as_bytes().to_vec();
        self.add(at, Some(folder.to_path_buf()), Box::new(seed));
        self
    }

    fn add(&mut self, at: Vec<u8>, host: Option<PathBuf>, source: Box<dyn Source>) {
        self.places.push(Over { at, host, source });
        // The deepest place first, so a path finds the place nearest to it.
        self.places
            .sort_by_key(|over| std::cmp::Reverse(over.at.len()));
    }

    /// The source that holds `path`, whether it is a place's, and the path inside it.
    fn route<'p>(&self, path: &'p [u8]) -> (&dyn Source, bool, &'p [u8]) {
        for over in &self.places {
            if let Some(rest) = inside(path, &over.at) {
                return (&*over.source, true, rest);
            }
        }
        (&*self.root, false, path)
    }

    /// Whether `path` is a folder on the way to a place, above it.
    fn leads_to_a_place(&self, path: &[u8]) -> bool {
        self.places.iter().any(|place| {
            path.is_empty()
                || (place.at.len() > path.len()
                    && place.at.starts_with(path)
                    && place.at[path.len()] == b'/')
        })
    }
}

impl Source for Composed {
    fn list(&self, path: &[u8]) -> Result<Vec<SourceEntry>, SourceError> {
        let (source, _, rest) = self.route(path);
        let mut entries = match source.list(rest) {
            Ok(entries) => entries,
            // A folder on the way to a place that the root does not have is made, empty.
            Err(_) if self.leads_to_a_place(path) => vec![],
            Err(error) => return Err(error),
        };
        // Each place, and each folder on the way to one, whose folder is `path`, over what is there.
        for place in &self.places {
            let mut at: &[u8] = &place.at;
            loop {
                let (parent, name) = split(at);
                if parent == path {
                    let host = (at == place.at.as_slice()).then_some(place.host.as_deref());
                    let is_place = host.is_some();
                    let host = host.flatten();
                    let keep = !is_place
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
        let (source, _, rest) = self.route(path);
        source.open(rest)
    }

    fn shared(&self, path: &[u8]) -> Option<SharedRef> {
        let (source, _, rest) = self.route(path);
        source.shared(rest)
    }

    fn read_link(&self, path: &[u8]) -> Result<Vec<u8>, SourceError> {
        let (source, place, rest) = self.route(path);
        if rest.is_empty() && place {
            return Err(SourceError {
                kind: SourceErrorKind::NotFound,
                detail: "a place is a folder".into(),
            });
        }
        source.read_link(rest)
    }
}

/// Copies the root image's trust bundle into the world's root folder, its upper folder, when the
/// folder has none of its own, so that the relay's authority appended there adds to the
/// image's certificates rather than hiding them. A root image with no bundle leaves the folder
/// as it was. Only the machine calls it, on a system that has the tier.
#[cfg(unix)]
pub fn seed_trust_bundle(root: &Path, root_image: &Path) -> std::io::Result<()> {
    let bundle = root.join(poet_sandbox::TRUST_BUNDLE);
    if bundle.symlink_metadata().is_ok() {
        return Ok(());
    }
    let mapped = poet_vm_layer::MappedImage::open(root_image)
        .map_err(|e| std::io::Error::other(format!("the root image: {e}")))?;
    let image = mapped.image();
    let path = format!("/{}", poet_sandbox::TRUST_BUNDLE);
    let Some(entry) = crate::command::lookup(&image, b"/", path.as_bytes()) else {
        return Ok(());
    };
    if entry.kind() != Kind::File {
        return Ok(());
    }
    let bytes = image
        .content(&entry)
        .map_err(|e| std::io::Error::other(format!("the root image: {e}")))?;
    if let Some(folder) = bundle.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(&bundle, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A world rooted in an image keeps the image's certificates when the relay's authority is
    /// added: the bundle is copied up first, and a bundle the folder has already is kept.
    #[cfg(unix)]
    #[test]
    fn the_relays_authority_is_added_to_the_root_images_bundle_not_in_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("etc/ssl/certs")).unwrap();
        fs::write(
            tree.join("etc/ssl/certs/ca-certificates.crt"),
            "PUBLIC ROOTS\n",
        )
        .unwrap();
        let image = dir.path().join("root.img");
        poet_vm_layer::snapshot(&DirSource::new(&tree), &image).unwrap();

        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        seed_trust_bundle(&root, &image).unwrap();
        poet_sandbox::trust_in(&root, "RELAY AUTHORITY").unwrap();
        let bundle = fs::read_to_string(root.join(poet_sandbox::TRUST_BUNDLE)).unwrap();
        assert!(bundle.starts_with("PUBLIC ROOTS\n"), "{bundle}");
        assert!(bundle.contains("RELAY AUTHORITY"), "{bundle}");

        seed_trust_bundle(&root, &image).unwrap();
        let again = fs::read_to_string(root.join(poet_sandbox::TRUST_BUNDLE)).unwrap();
        assert_eq!(again, bundle, "a bundle the folder has is kept");

        let bare = dir.path().join("bare");
        fs::create_dir_all(bare.join("bin")).unwrap();
        let bare_image = dir.path().join("bare.img");
        poet_vm_layer::snapshot(&DirSource::new(&bare), &bare_image).unwrap();
        let empty = dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        seed_trust_bundle(&empty, &bare_image).unwrap();
        assert!(
            fs::read_dir(&empty).unwrap().next().is_none(),
            "nothing to copy"
        );
    }

    fn image_of(composed: &Composed, dir: &Path) -> poet_vm_layer::MappedImage {
        let path = dir.join("world.img");
        poet_vm_layer::snapshot(composed, &path).unwrap();
        poet_vm_layer::MappedImage::open(&path).unwrap()
    }

    fn read(image: &poet_vm_image::Image<'_>, path: &[u8]) -> Option<Vec<u8>> {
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

    // Modes and links are made with Unix calls; the composition itself is the same everywhere.
    #[cfg(unix)]
    #[test]
    fn a_disk_image_is_packed_at_its_guest_path_with_its_entries_as_they_are() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (root, pack) = (dir.path().join("root"), dir.path().join("pack"));
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/sh"), "shell").unwrap();
        fs::create_dir_all(pack.join("bin")).unwrap();
        fs::write(pack.join("bin/cargo"), "cargo").unwrap();
        fs::set_permissions(pack.join("bin/cargo"), fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("bin/cargo", pack.join("cargo")).unwrap();
        let pack_image = dir.path().join("pack.img");
        poet_vm_layer::snapshot(&DirSource::new(&pack), &pack_image).unwrap();
        let bytes: ImageBytes = Arc::new(fs::read(&pack_image).unwrap());
        let composed = Composed::new(&root, vec![])
            .with_image("/toolchains/rust", ImageSource::new(bytes).unwrap());
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&composed, &out);
        let image = mapped.image();
        assert_eq!(read(&image, b"bin/sh").as_deref(), Some(&b"shell"[..]));
        let cargo = image.find(b"toolchains/rust/bin/cargo").unwrap().unwrap();
        assert_eq!(image.content(&cargo).unwrap(), b"cargo");
        assert_eq!(cargo.mode() & 0o777, 0o755);
        let link = image.find(b"toolchains/rust/cargo").unwrap().unwrap();
        assert_eq!(image.link_target(&link).unwrap(), b"bin/cargo");
        assert!(ImageSource::new(Arc::new(b"not an image".to_vec())).is_err());
    }

    #[test]
    fn an_overlay_does_not_show_a_cache_or_a_skipped_path_of_the_lower_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (root, lower, upper) = (
            dir.path().join("root"),
            dir.path().join("lower"),
            dir.path().join("upper"),
        );
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
        for (path, text) in [
            (".gitignore", "target/\nrepos/\nplain/\n"),
            ("src/main.rs", "fn main() {}"),
            ("target/CACHEDIR.TAG", tag),
            ("target/debug/big", "cache"),
            ("plain/a.txt", "ignored, no tag"),
            ("repos/x/y.txt", "skipped"),
            ("docs/note.txt", "kept"),
        ] {
            let path = lower.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::create_dir_all(upper.join("target")).unwrap();
        fs::write(upper.join("target/made.txt"), "the run's").unwrap();
        fs::create_dir(&root).unwrap();
        let hide = poet_sandbox::Hide {
            review: vec![],
            skip: vec!["repos/".into(), "docs/".into()],
            skip_ignored: false,
        };
        let source =
            OverlaySource::new(&lower, &upper).hiding(Arc::new(Unseen::new(&lower, &hide)));
        let composed = Composed::new(&root, vec![]).with_overlay("/work", &lower, source);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&composed, &out);
        let image = mapped.image();
        assert!(image.find(b"work/src/main.rs").unwrap().is_some());
        assert!(
            image.find(b"work/plain/a.txt").unwrap().is_some(),
            "ignored, but not a cache: shown"
        );
        assert!(image.find(b"work/target/debug/big").unwrap().is_none());
        assert!(image.find(b"work/target/CACHEDIR.TAG").unwrap().is_none());
        assert!(
            image.find(b"work/target/made.txt").unwrap().is_some(),
            "what the layer holds is shown"
        );
        assert!(image.find(b"work/repos").unwrap().is_none());
        assert!(image.find(b"work/docs").unwrap().is_none());
    }

    // The form of the upper folder is written with extended attributes, which the tests set on macOS.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_overlay_shows_the_lower_folder_under_the_upper_one_as_overlayfs_does() {
        let dir = tempfile::tempdir().unwrap();
        let (root, lower, upper) = (
            dir.path().join("root"),
            dir.path().join("lower"),
            dir.path().join("upper"),
        );
        for (path, text) in [
            ("kept.txt", "lower"),
            ("shadowed.txt", "lower"),
            ("gone.txt", "lower"),
            ("redone/old.txt", "lower"),
        ] {
            let path = lower.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::create_dir_all(upper.join("redone")).unwrap();
        poet_sandbox_upper::set_opaque(&upper.join("redone")).unwrap();
        fs::write(upper.join("redone/new.txt"), "upper").unwrap();
        fs::write(upper.join("shadowed.txt"), "upper").unwrap();
        poet_sandbox_upper::set_override(&upper.join("shadowed.txt"), 0o100_755).unwrap();
        poet_sandbox_upper::write_whiteout(&upper.join("gone.txt")).unwrap();
        fs::create_dir(&root).unwrap();
        let composed = Composed::new(&root, vec![]).with_overlay(
            "/work",
            &lower,
            OverlaySource::new(&lower, &upper),
        );
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&composed, &out);
        let image = mapped.image();
        assert_eq!(
            read(&image, b"work/kept.txt").as_deref(),
            Some(&b"lower"[..])
        );
        assert_eq!(
            read(&image, b"work/shadowed.txt").as_deref(),
            Some(&b"upper"[..])
        );
        let shadowed = image.find(b"work/shadowed.txt").unwrap().unwrap();
        assert_eq!(
            shadowed.mode() & 0o777,
            0o755,
            "the guest's mode, from the mark"
        );
        assert!(image.find(b"work/gone.txt").unwrap().is_none());
        assert!(image.find(b"work/redone/old.txt").unwrap().is_none());
        assert!(image.find(b"work/redone/new.txt").unwrap().is_some());
    }

    /// A seed at a path the project hides, a cache, is shown there in place of the project's
    /// cache, and the guest's writes under it go to its folder in the upper folder: its image is
    /// unchanged, and so is the project.
    #[test]
    fn a_seed_shows_under_a_hidden_path_and_takes_no_write() {
        use poet_vm_image::layer::{Capacity, Layer, LayerLayout};
        let dir = tempfile::tempdir().unwrap();
        let (root, lower, upper, tree) = (
            dir.path().join("root"),
            dir.path().join("lower"),
            dir.path().join("upper"),
            dir.path().join("tree"),
        );
        let tag = "Signature: 8a477f597d28d172789f06886806bc55\n";
        for (path, text) in [
            (".gitignore", "target/\n"),
            ("src/main.rs", "fn main() {}"),
            ("target/CACHEDIR.TAG", tag),
            ("target/debug/stale", "the project's cache"),
        ] {
            let path = lower.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::create_dir_all(tree.join("debug")).unwrap();
        fs::write(tree.join("debug/out.bin"), "built").unwrap();
        for folder in [&root, &upper] {
            fs::create_dir(folder).unwrap();
        }
        let seed_image = dir.path().join("seed.img");
        poet_vm_layer::snapshot(&DirSource::new(&tree), &seed_image).unwrap();
        let seed_bytes = fs::read(&seed_image).unwrap();
        let bytes: ImageBytes = Arc::new(seed_bytes.clone());

        let folder = crate::apply::seed_folder(&upper, &lower, "target").unwrap();
        let hide = poet_sandbox::Hide {
            review: vec![],
            skip: vec![],
            skip_ignored: false,
        };
        let project =
            OverlaySource::new(&lower, &upper).hiding(Arc::new(Unseen::new(&lower, &hide)));
        let seed = OverlaySource::over(Box::new(ImageSource::new(bytes.clone()).unwrap()), &folder);
        let composed = Composed::new(&root, vec![])
            .with_overlay("/work", &lower, project)
            .with_seed("/work/target", &folder, seed);
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let mapped = image_of(&composed, &out);
        let image = mapped.image();
        assert_eq!(
            read(&image, b"work/target/debug/out.bin").as_deref(),
            Some(&b"built"[..])
        );
        assert!(image.find(b"work/target/debug/stale").unwrap().is_none());
        assert!(image.find(b"work/target/CACHEDIR.TAG").unwrap().is_none());
        assert!(image.find(b"work/src/main.rs").unwrap().is_some());

        let capacity = Capacity {
            entries: 64,
            path_bytes: 4096,
            extents: 64,
            data_pages: 64,
        };
        let mut mem = vec![0u8; LayerLayout::new(capacity).unwrap().total as usize];
        let mut layer = Layer::new(&mut mem, &image, capacity, 64).unwrap();
        const NS: i64 = 1_700_000_000_000_000_000;
        layer
            .write(b"work/target/debug/out.bin", 0, b"CHANGED", NS)
            .unwrap();
        layer
            .create_file(b"work/target/new.txt", 0o644, NS)
            .unwrap();
        let targets = [
            crate::apply::Target {
                at: vec![],
                host: root.clone(),
                writable: true,
                lower: None,
            },
            crate::apply::Target {
                at: b"work".to_vec(),
                host: upper.clone(),
                writable: true,
                lower: Some(crate::apply::Lower::Folder(lower.clone())),
            },
            crate::apply::Target {
                at: b"work/target".to_vec(),
                host: folder.clone(),
                writable: true,
                lower: Some(crate::apply::Lower::Image(bytes)),
            },
        ];
        crate::apply::write_changes(&layer.view(), &targets).unwrap();
        assert_eq!(
            fs::read_to_string(folder.join("debug/out.bin")).unwrap(),
            "CHANGED"
        );
        assert!(folder.join("new.txt").is_file());
        assert_eq!(
            fs::read(&seed_image).unwrap(),
            seed_bytes,
            "the image takes no write"
        );
        assert_eq!(
            fs::read_to_string(lower.join("target/debug/stale")).unwrap(),
            "the project's cache"
        );
        assert!(!lower.join("target/new.txt").exists());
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
        let digest = poet_vm_image::build::digest(&DirSource::new(&root)).unwrap();
        assert_eq!(
            image.digest(),
            digest,
            "the same digest as the folder alone"
        );
    }
}

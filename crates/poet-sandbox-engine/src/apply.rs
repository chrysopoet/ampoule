//! A run's changes written to the folders they belong to (ADR nbn5): each change of the run's layer
//! against the world's image goes under the read-write grant that holds its path, or else into the
//! root folder, which is the caller's clone. A change under a read-only grant, or to a grant's own
//! folder, is dropped. A change under a layer's overlay goes into its upper folder, in the form
//! overlayfs writes (`ampoule_upper`), which the layer workspace reads.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use poet_vm_image::layer::{Change, LayerView};

/// A folder of the host that a part of the world is written to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The world's path it holds, without the leading `/`; empty for the root.
    pub at: Vec<u8>,
    /// The host folder.
    pub host: PathBuf,
    /// Whether the world's writes reach it.
    pub writable: bool,
    /// What lies under `host`, when `host` is an upper folder: a layer's lower folder, or the root
    /// image under the root folder.
    pub lower: Option<Lower>,
}

/// What an upper folder lies over.
#[derive(Clone)]
pub enum Lower {
    /// A host folder: a layer's lower folder.
    Folder(PathBuf),
    /// A carboy image: the world's root image.
    Image(crate::compose::ImageBytes),
}

impl std::fmt::Debug for Lower {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Lower::Folder(path) => f.debug_tuple("Folder").field(path).finish(),
            Lower::Image(_) => f.write_str("Image"),
        }
    }
}

impl PartialEq for Lower {
    fn eq(&self, other: &Lower) -> bool {
        match (self, other) {
            (Lower::Folder(a), Lower::Folder(b)) => a == b,
            (Lower::Image(a), Lower::Image(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for Lower {}

/// What a lower has at a path: whether it is a folder, and its permission bits as the guest sees
/// them; `None` when it has nothing there.
impl Lower {
    fn at(&self, rest: &Path) -> Option<(bool, u32)> {
        match self {
            Lower::Folder(folder) => fs::symlink_metadata(folder.join(rest))
                .ok()
                .map(|meta| (meta.is_dir(), poet_sandbox_upper::host_permissions(&meta))),
            Lower::Image(bytes) => {
                let image = poet_vm_image::Image::open((**bytes).as_ref()).ok()?;
                let mut path = vec![];
                for part in rest.components() {
                    if !path.is_empty() {
                        path.push(b'/');
                    }
                    path.extend_from_slice(part.as_os_str().as_encoded_bytes());
                }
                let entry = if path.is_empty() {
                    image.root().ok()?
                } else {
                    image.find(&path).ok()??
                };
                Some((
                    entry.kind() == poet_vm_image::Kind::Folder,
                    entry.mode() & 0o7777,
                ))
            }
        }
    }
}

/// Where a change under an overlay lies: the upper folder, what it lies over, and its path in both.
struct Overlaid {
    upper: PathBuf,
    lower: Lower,
    rest: PathBuf,
}

/// One change, owned, with the host path it goes to.
enum Edit {
    Remove,
    Folder(u32),
    File {
        path: Vec<u8>,
        mode: u32,
        modified: i64,
    },
    Symlink(Vec<u8>),
    /// A FIFO or a socket node, with its mode.
    Node(poet_vm_image::Kind, u32),
}

/// A change and where it goes.
struct Step {
    host: PathBuf,
    change: Edit,
    overlaid: Option<Overlaid>,
}

/// The target that holds `path`: the deepest one it lies in, and the path inside it.
fn target_of<'t, 'p>(targets: &'t [Target], path: &'p [u8]) -> Option<(&'t Target, &'p [u8])> {
    let mut best: Option<(&Target, &[u8])> = None;
    for target in targets {
        let rest: Option<&[u8]> = if target.at.is_empty() {
            Some(path)
        } else if path == target.at.as_slice() {
            Some(b"")
        } else if path.len() > target.at.len()
            && path.starts_with(&target.at)
            && path[target.at.len()] == b'/'
        {
            Some(&path[target.at.len() + 1..])
        } else {
            None
        };
        if let Some(rest) = rest {
            if best.is_none_or(|(b, _)| b.at.len() < target.at.len()) {
                best = Some((target, rest));
            }
        }
    }
    best
}

fn host_path(base: &Path, rest: &[u8]) -> io::Result<PathBuf> {
    let text = std::str::from_utf8(rest)
        .map_err(|_| io::Error::other("a path of the layer that is not UTF-8"))?;
    let mut path = base.to_path_buf();
    for part in text.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(io::Error::other(format!(
                "a path of the layer that is not normal: {text}"
            )));
        }
        path.push(part);
    }
    Ok(path)
}

fn depth(path: &Path) -> usize {
    path.components().count()
}

/// Whether the world's path `path`, written to the host path `host`, lies above another target
/// whose host folder lies in `host`.
fn holds_a_target(targets: &[Target], path: &[u8], host: &Path) -> bool {
    targets.iter().any(|other| {
        other.at.len() > path.len()
            && other.at.starts_with(path)
            && other.at[path.len()] == b'/'
            && other.host.starts_with(host)
    })
}

/// Makes the folder of a seed at `path`, relative and checked by the core, in the upper folder
/// `upper`: each folder on the way that is not there is made with the mode of the lower folder
/// `lower` at its path. Gives the seed's folder. A file, a link or a whiteout on the way is
/// refused, so the folder never leads out of `upper`.
pub fn seed_folder(upper: &Path, lower: &Path, path: &str) -> io::Result<PathBuf> {
    walk_seed(upper, Some(&Lower::Folder(lower.to_path_buf())), path)
}

/// Checks that every folder from the upper folder `upper` to its seed's folder at `path` is a
/// folder, not a link: what [`seed_folder`] made is still there. Gives the seed's folder.
pub fn check_seed_folder(upper: &Path, path: &str) -> io::Result<PathBuf> {
    walk_seed(upper, None, path)
}

/// [`seed_folder`] when `lower` is given, [`check_seed_folder`] when not.
fn walk_seed(upper: &Path, lower: Option<&Lower>, path: &str) -> io::Result<PathBuf> {
    let refused = |at: &Path| {
        io::Error::other(format!(
            "{} is not a folder on the way to a seed",
            at.display()
        ))
    };
    if !fs::symlink_metadata(upper)?.is_dir() {
        return Err(refused(upper));
    }
    let mut host = upper.to_path_buf();
    let mut rest = PathBuf::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(io::Error::other(format!(
                "a seed's path that is not normal: {path}"
            )));
        }
        host.push(part);
        rest.push(part);
        match fs::symlink_metadata(&host) {
            Ok(meta) if meta.is_dir() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound && lower.is_some() => {
                fs::create_dir(&host)?;
                let mode = lower
                    .and_then(|lower| lower.at(&rest))
                    .filter(|(folder, _)| *folder)
                    .map_or(0o755, |(_, mode)| mode);
                set_mode(&host, mode)?;
            }
            Ok(_) => return Err(refused(&host)),
            Err(error) => return Err(error),
        }
    }
    Ok(host)
}

/// Writes every change of `view` to the target it belongs to. Gives how many changes were written. Removals go first, deepest first, then folders, shallowest
/// first, then files and links, so each change finds its folder there.
pub fn write_changes(view: &LayerView<'_, '_, '_>, targets: &[Target]) -> io::Result<usize> {
    let mut steps: Vec<Step> = vec![];
    let mut failure: Option<io::Error> = None;
    view.changes(&mut |path, change| {
        if failure.is_some() {
            return;
        }
        let Some((target, rest)) = target_of(targets, path) else {
            return;
        };
        // A grant's own folder is the grant's, and a read-only grant takes no write.
        if !target.writable || rest.is_empty() {
            return;
        }
        // Ephemeral guest scratch under `/tmp` on the root target may contain non-UTF-8 test
        // filenames that cannot be stored on macOS/Windows host filesystems; skip only those
        // while keeping `/work` and all explicit grants strictly UTF-8 enforced.
        if target.at.is_empty() && rest.starts_with(b"tmp/") && std::str::from_utf8(rest).is_err() {
            return;
        }
        let host = match host_path(&target.host, rest) {
            Ok(host) => host,
            Err(error) => {
                failure = Some(error);
                return;
            }
        };
        // A folder that holds another target's host folder, such as a seed's folder in the upper
        // folder, stays as it is: removed or made a link, it would take the other target with it,
        // or lead that target's writes out of its folder.
        if holds_a_target(targets, path, &host) {
            return;
        }
        let overlaid = target.lower.as_ref().map(|lower| Overlaid {
            upper: target.host.clone(),
            lower: lower.clone(),
            rest: host
                .strip_prefix(&target.host)
                .expect("made under it")
                .to_path_buf(),
        });
        let change = match change {
            Change::Removed => Edit::Remove,
            Change::Folder { mode, .. } => Edit::Folder(mode),
            Change::File { mode, modified, .. } => Edit::File {
                path: path.to_vec(),
                mode,
                modified,
            },
            Change::Symlink { target, .. } => Edit::Symlink(target.to_vec()),
            Change::Node { kind, mode, .. } => Edit::Node(kind, mode),
        };
        steps.push(Step {
            host,
            change,
            overlaid,
        });
    })
    .map_err(|error| io::Error::other(format!("the run's layer cannot be read: {error:?}")))?;
    if let Some(error) = failure {
        return Err(error);
    }
    let order = |step: &Step| match step.change {
        Edit::Remove => (0, usize::MAX - depth(&step.host)),
        Edit::Folder(_) => (1, depth(&step.host)),
        Edit::File { .. } | Edit::Symlink(..) | Edit::Node(..) => (2, 0),
    };
    steps.sort_by_key(order);
    let count = steps.len();
    let mut deferred_modes: Vec<(PathBuf, u32)> = vec![];
    for Step {
        host,
        change,
        overlaid,
    } in steps
    {
        if let Some(overlaid) = &overlaid {
            copy_up_parents(overlaid, &mut deferred_modes)?;
        }
        match change {
            Edit::Remove => {
                remove(&host)?;
                // A path the lower folder has is hidden by a whiteout; one it lacks is gone.
                if let Some(overlaid) = &overlaid {
                    if overlaid.lower.at(&overlaid.rest).is_some() {
                        poet_sandbox_upper::write_whiteout(&host)?;
                    }
                }
            }
            Edit::Folder(mode) => {
                let replaced = match fs::symlink_metadata(&host) {
                    Ok(meta) if meta.is_dir() => false,
                    Ok(_) => {
                        fs::remove_file(&host)?;
                        fs::create_dir(&host)?;
                        true
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir(&host)?;
                        false
                    }
                    Err(error) => return Err(error),
                };
                // A folder made where a path was deleted, or over a lower entry that is no folder,
                // hides the lower folder's entries, as overlayfs marks it.
                if let Some(overlaid) = &overlaid {
                    let lower = overlaid.lower.at(&overlaid.rest);
                    if replaced || lower.is_some_and(|(folder, _)| !folder) {
                        poet_sandbox_upper::set_opaque(&host)?;
                    }
                }
                // Keep newly created/updated directories owner-writable until child files are
                // written (e.g. Go's 0555 module cache directories), then restore final modes
                // deepest-first below.
                set_mode(&host, (mode & 0o7777) | 0o700)?;
                deferred_modes.push((host, mode));
            }
            Edit::File {
                path,
                mode,
                modified,
            } => {
                // In an upper folder an entry may carry the form's marks, which a new file drops.
                if overlaid.is_some() {
                    remove(&host)?;
                }
                clear_for_file(&host)?;
                let mut file = fs::File::create(&host)?;
                match view.find_image_bytes(&path) {
                    Ok(Some(bytes)) => file.write_all(bytes)?,
                    _ => copy_from_layer(view, &path, &mut file)?,
                }
                let modified = UNIX_EPOCH + Duration::from_nanos(modified.max(0) as u64);
                file.set_modified(modified)?;
                drop(file);
                set_mode(&host, mode)?;
            }
            Edit::Symlink(target) => {
                if overlaid.is_some() {
                    remove(&host)?;
                }
                clear_for_file(&host)?;
                let target = std::str::from_utf8(&target)
                    .map_err(|_| io::Error::other("a link's target that is not UTF-8"))?;
                poet_sandbox::make_symlink(Path::new(target), &host)?;
            }
            Edit::Node(kind, mode) => {
                if overlaid.is_some() {
                    remove(&host)?;
                }
                clear_for_file(&host)?;
                make_node(&host, kind)?;
                set_mode(&host, mode)?;
            }
        }
    }
    deferred_modes.sort_by_key(|(path, _)| usize::MAX - depth(path));
    for (host, mode) in deferred_modes {
        set_mode(&host, mode)?;
    }
    Ok(count)
}

/// Makes a FIFO or a socket node at `host`, as overlayfs keeps one in an upper folder: a FIFO with
/// `mkfifo`, a socket node by binding a socket there, which leaves the node when it closes.
#[cfg(unix)]
fn make_node(host: &Path, kind: poet_vm_image::Kind) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    match kind {
        poet_vm_image::Kind::Socket => std::os::unix::net::UnixListener::bind(host).map(drop),
        _ => {
            let path = std::ffi::CString::new(host.as_os_str().as_bytes())
                .map_err(|_| io::Error::other("a path with a NUL byte"))?;
            // SAFETY: `path` is a NUL-terminated string that lives through the call.
            if unsafe { libc::mkfifo(path.as_ptr(), 0o600) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }
}

/// No system without a belljar platform runs this tier, and it has no FIFO to make.
#[cfg(not(unix))]
fn make_node(_host: &Path, _kind: poet_vm_image::Kind) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "a FIFO or a socket node on this system",
    ))
}

/// Makes the folders that hold a change under an overlay in its upper folder, each with the mode of
/// the lower folder at its path, as overlayfs copies a folder up.
fn copy_up_parents(
    overlaid: &Overlaid,
    deferred_modes: &mut Vec<(PathBuf, u32)>,
) -> io::Result<()> {
    let Some(parent) = overlaid.rest.parent() else {
        return Ok(());
    };
    let mut at = PathBuf::new();
    for part in parent.components() {
        at.push(part);
        let upper = overlaid.upper.join(&at);
        let replaced = match fs::symlink_metadata(&upper) {
            Ok(meta) if meta.is_dir() => continue,
            Ok(_) => {
                fs::remove_file(&upper)?;
                true
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        fs::create_dir(&upper)?;
        if replaced {
            poet_sandbox_upper::set_opaque(&upper)?;
        }
        if let Some((true, mode)) = overlaid.lower.at(&at) {
            set_mode(&upper, (mode & 0o7777) | 0o700)?;
            deferred_modes.push((upper, mode));
        }
    }
    Ok(())
}

fn copy_from_layer(
    view: &LayerView<'_, '_, '_>,
    path: &[u8],
    file: &mut fs::File,
) -> io::Result<()> {
    let mut buf = vec![0u8; 1 << 20];
    let mut offset = 0u64;
    loop {
        let n = view.read_at(path, offset, &mut buf).map_err(|error| {
            io::Error::other(format!("the run's layer cannot be read: {error:?}"))
        })?;
        if n == 0 {
            return Ok(());
        }
        file.write_all(&buf[..n])?;
        offset += n as u64;
    }
}

/// Removes what is at `host`, whatever it is; nothing there is fine.
fn remove(host: &Path) -> io::Result<()> {
    match fs::symlink_metadata(host) {
        Ok(meta) if meta.is_dir() => match fs::remove_dir_all(host) {
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                make_tree_writable(host);
                fs::remove_dir_all(host)
            }
            other => other,
        },
        Ok(_) => fs::remove_file(host),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn make_tree_writable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                make_tree_writable(&entry.path());
            }
        }
    }
}

#[cfg(not(unix))]
fn make_tree_writable(_dir: &Path) {}

/// Removes a folder or a link at `host`, where a file or a link is to be written.
fn clear_for_file(host: &Path) -> io::Result<()> {
    match fs::symlink_metadata(host) {
        Ok(meta) if meta.is_dir() || meta.file_type().is_symlink() => remove(host),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn set_mode(host: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(host, fs::Permissions::from_mode(mode & 0o7777))
}

#[cfg(not(unix))]
fn set_mode(_host: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use poet_vm_image::layer::{Capacity, Layer};

    const NS: i64 = 1_700_000_000_000_000_000;

    #[test]
    fn each_change_reaches_the_folder_it_belongs_to() {
        let dir = tempfile::tempdir().unwrap();
        let (root, work, vendor) = (
            dir.path().join("root"),
            dir.path().join("work"),
            dir.path().join("vendor"),
        );
        for folder in [&root, &work, &vendor] {
            fs::create_dir(folder).unwrap();
        }
        fs::create_dir(root.join("tmp")).unwrap();
        fs::write(work.join("old.txt"), "old").unwrap();
        fs::write(work.join("moved.txt"), "moved bytes").unwrap();
        fs::create_dir(work.join("gone")).unwrap();
        fs::write(work.join("gone/inside"), "x").unwrap();
        fs::write(vendor.join("lib.txt"), "vendor").unwrap();
        // The image is the world as the run began, made from the same folders.
        let composed = crate::compose::Composed::new(
            &root,
            vec![
                crate::compose::Place::new("/work", &work),
                crate::compose::Place::new("/vendor", &vendor),
            ],
        );
        let image_path = dir.path().join("world.img");
        poet_vm_layer::snapshot(&composed, &image_path).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();
        let capacity = Capacity {
            entries: 64,
            path_bytes: 4096,
            extents: 64,
            data_pages: 64,
        };
        let total = poet_vm_image::layer::LayerLayout::new(capacity)
            .unwrap()
            .total as usize;
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, capacity, 64).unwrap();
        layer.create_file(b"work/new.txt", 0o640, NS).unwrap();
        layer
            .write(b"work/new.txt", 0, b"from the run", NS)
            .unwrap();
        layer.write(b"work/old.txt", 0, b"OLD", NS).unwrap();
        layer
            .rename(b"work/moved.txt", b"work/renamed.txt")
            .unwrap();
        layer.mkdir(b"work/made", 0o750, NS).unwrap();
        layer.symlink(b"work/made/link", b"../new.txt", NS).unwrap();
        layer.remove(b"work/gone/inside").unwrap();
        layer.remove(b"work/gone").unwrap();
        layer.create_file(b"tmp/scratch", 0o600, NS).unwrap();
        layer.write(b"tmp/scratch", 0, b"root's", NS).unwrap();
        layer.create_file(b"vendor/sneaked.txt", 0o644, NS).unwrap();
        layer.write(b"vendor/lib.txt", 0, b"VENDOR", NS).unwrap();
        let view = layer.view();
        let targets = [
            Target {
                at: vec![],
                host: root.clone(),
                writable: true,
                lower: None,
            },
            Target {
                at: b"work".to_vec(),
                host: work.clone(),
                writable: true,
                lower: None,
            },
            Target {
                at: b"vendor".to_vec(),
                host: vendor.clone(),
                writable: false,
                lower: None,
            },
        ];
        write_changes(&view, &targets).unwrap();
        let text = |path: PathBuf| fs::read_to_string(path).unwrap();
        assert_eq!(text(work.join("new.txt")), "from the run");
        assert_eq!(text(work.join("old.txt")), "OLD");
        assert!(!work.join("moved.txt").exists());
        assert_eq!(text(work.join("renamed.txt")), "moved bytes");
        assert!(work.join("made").is_dir());
        // Unix only: Wine reports a link made with `symlink_file` as made, but it is not on disk
        // (as ampoule-sandbox's links test says), so the link cannot be checked there.
        #[cfg(unix)]
        assert_eq!(
            fs::read_link(work.join("made/link")).unwrap(),
            PathBuf::from("../new.txt")
        );
        assert!(!work.join("gone").exists());
        assert_eq!(text(root.join("tmp/scratch")), "root's");
        // The read-only grant takes nothing.
        assert!(!vendor.join("sneaked.txt").exists());
        assert_eq!(text(vendor.join("lib.txt")), "vendor");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(work.join("new.txt")), 0o640);
            assert_eq!(mode(work.join("made")), 0o750);
        }
    }

    /// A FIFO and a socket node the run made reach the root folder as nodes of their kind, with
    /// their modes, and under an overlay into its upper folder.
    #[cfg(unix)]
    #[test]
    fn a_fifo_and_a_socket_node_reach_their_folder_as_nodes() {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let (root, upper, lower) = (
            dir.path().join("root"),
            dir.path().join("upper"),
            dir.path().join("lower"),
        );
        for folder in [&root, &upper, &lower] {
            fs::create_dir(folder).unwrap();
        }
        fs::create_dir(root.join("run")).unwrap();
        fs::create_dir(lower.join("sub")).unwrap();
        let composed = crate::compose::Composed::new(
            &root,
            vec![crate::compose::Place::new("/project", &lower)],
        );
        let image_path = dir.path().join("world.img");
        poet_vm_layer::snapshot(&composed, &image_path).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();
        let capacity = Capacity {
            entries: 64,
            path_bytes: 4096,
            extents: 64,
            data_pages: 64,
        };
        let total = poet_vm_image::layer::LayerLayout::new(capacity)
            .unwrap()
            .total as usize;
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, capacity, 64).unwrap();
        layer.make_fifo(b"run/pipe", 0o640, NS).unwrap();
        layer.make_socket(b"run/sock", 0o600, NS).unwrap();
        layer.make_fifo(b"project/sub/pipe", 0o644, NS).unwrap();
        let view = layer.view();
        let targets = [
            Target {
                at: vec![],
                host: root.clone(),
                writable: true,
                lower: None,
            },
            Target {
                at: b"project".to_vec(),
                host: upper.clone(),
                writable: true,
                lower: Some(Lower::Folder(lower.clone())),
            },
        ];
        assert_eq!(write_changes(&view, &targets).unwrap(), 3);
        let meta = |p: PathBuf| fs::symlink_metadata(p).unwrap();
        assert!(meta(root.join("run/pipe")).file_type().is_fifo());
        assert_eq!(
            meta(root.join("run/pipe")).permissions().mode() & 0o777,
            0o640
        );
        assert!(meta(root.join("run/sock")).file_type().is_socket());
        assert_eq!(
            meta(root.join("run/sock")).permissions().mode() & 0o777,
            0o600
        );
        assert!(meta(upper.join("sub/pipe")).file_type().is_fifo());
        assert!(
            fs::symlink_metadata(lower.join("sub/pipe")).is_err(),
            "the lower folder is unchanged"
        );
    }

    /// A project at `project`, its layer's upper folder, and a seed at `project/a/b` made from
    /// `seed`'s files: the folders, the world's image as a run begins, and the targets.
    #[cfg(unix)]
    struct Seeded {
        dir: tempfile::TempDir,
        upper: PathBuf,
        seed_image: PathBuf,
        world: PathBuf,
        targets: Vec<Target>,
    }

    #[cfg(unix)]
    fn seeded(seed: &[(&str, &str)]) -> Seeded {
        use crate::compose::{Composed, ImageSource, OverlaySource};
        let dir = tempfile::tempdir().unwrap();
        let (root, lower, upper, tree) = (
            dir.path().join("root"),
            dir.path().join("lower"),
            dir.path().join("upper"),
            dir.path().join("tree"),
        );
        for folder in [&root, &lower, &upper, &tree] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(lower.join("kept.txt"), "the project's").unwrap();
        for (path, text) in seed {
            fs::write(tree.join(path), text).unwrap();
        }
        let seed_image = dir.path().join("seed.img");
        poet_vm_layer::snapshot(&poet_vm_layer::DirSource::new(&tree), &seed_image).unwrap();
        let bytes: crate::compose::ImageBytes = std::sync::Arc::new(fs::read(&seed_image).unwrap());
        let folder = seed_folder(&upper, &lower, "a/b").unwrap();
        let composed = Composed::new(&root, vec![])
            .with_overlay("/project", &lower, OverlaySource::new(&lower, &upper))
            .with_seed(
                "/project/a/b",
                &folder,
                OverlaySource::over(Box::new(ImageSource::new(bytes.clone()).unwrap()), &folder),
            );
        let world = dir.path().join("world.img");
        poet_vm_layer::snapshot(&composed, &world).unwrap();
        let targets = vec![
            Target {
                at: vec![],
                host: root,
                writable: true,
                lower: None,
            },
            Target {
                at: b"project".to_vec(),
                host: upper.clone(),
                writable: true,
                lower: Some(Lower::Folder(lower)),
            },
            Target {
                at: b"project/a/b".to_vec(),
                host: folder,
                writable: true,
                lower: Some(Lower::Image(bytes)),
            },
        ];
        Seeded {
            dir,
            upper,
            seed_image,
            world,
            targets,
        }
    }

    #[cfg(unix)]
    const CAPACITY: Capacity = Capacity {
        entries: 64,
        path_bytes: 4096,
        extents: 64,
        data_pages: 64,
    };

    /// A guest's write and delete under a seed reach the seed's folder in the upper folder, a
    /// delete as a whiteout, and its image is unchanged. Whiteouts are written with the marks the
    /// tests set on macOS.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_guest_write_and_delete_under_a_seed_go_to_the_upper_folder() {
        let world = seeded(&[("x.txt", "seeded"), ("gone.txt", "seeded")]);
        let before = fs::read(&world.seed_image).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&world.world).unwrap();
        let image = mapped.image();
        let total = poet_vm_image::layer::LayerLayout::new(CAPACITY)
            .unwrap()
            .total as usize;
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, CAPACITY, 64).unwrap();
        layer.write(b"project/a/b/x.txt", 0, b"GUEST", NS).unwrap();
        layer
            .create_file(b"project/a/b/new.txt", 0o644, NS)
            .unwrap();
        layer.remove(b"project/a/b/gone.txt").unwrap();
        write_changes(&layer.view(), &world.targets).unwrap();
        let folder = world.upper.join("a/b");
        assert_eq!(fs::read_to_string(folder.join("x.txt")).unwrap(), "GUESTd");
        assert!(folder.join("new.txt").is_file());
        assert!(matches!(
            poet_sandbox_upper::classify(&folder.join("gone.txt")).unwrap(),
            Some((poet_sandbox_upper::Upper::Whiteout, _))
        ));
        assert_eq!(fs::read(&world.seed_image).unwrap(), before);
    }

    /// The folders on the way to a seed take no change: a guest that removes them and puts a link
    /// to a folder outside in their place changes nothing there, so a later write under the seed
    /// cannot follow the link out of the upper folder, and the seed's image is unchanged.
    #[cfg(unix)]
    #[test]
    fn a_folder_on_the_way_to_a_seed_takes_no_change_and_no_link() {
        let world = seeded(&[]);
        let before = fs::read(&world.seed_image).unwrap();
        let outside = world.dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&world.world).unwrap();
        let image = mapped.image();
        let total = poet_vm_image::layer::LayerLayout::new(CAPACITY)
            .unwrap()
            .total as usize;
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, CAPACITY, 64).unwrap();
        layer.remove(b"project/a/b").unwrap();
        layer.remove(b"project/a").unwrap();
        layer
            .symlink(b"project/a", outside.to_str().unwrap().as_bytes(), NS)
            .unwrap();
        layer.create_file(b"project/c.txt", 0o644, NS).unwrap();
        write_changes(&layer.view(), &world.targets).unwrap();
        let meta = fs::symlink_metadata(world.upper.join("a")).unwrap();
        assert!(meta.is_dir(), "still a folder, not a link");
        assert_eq!(
            check_seed_folder(&world.upper, "a/b").unwrap(),
            world.upper.join("a/b")
        );
        assert!(world.upper.join("c.txt").is_file(), "the rest is written");
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        assert_eq!(fs::read(&world.seed_image).unwrap(), before);
    }

    /// A seed's folder is made in the upper folder with its folders on the way, and a link on the
    /// way is refused, when it is made and when it is checked.
    #[cfg(unix)]
    #[test]
    fn a_seed_folder_with_a_link_on_the_way_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (upper, lower, outside) = (
            dir.path().join("upper"),
            dir.path().join("lower"),
            dir.path().join("outside"),
        );
        for folder in [&upper, &lower, &outside] {
            fs::create_dir(folder).unwrap();
        }
        assert_eq!(
            seed_folder(&upper, &lower, "a/b").unwrap(),
            upper.join("a/b")
        );
        assert!(check_seed_folder(&upper, "a/b").is_ok());
        fs::remove_dir_all(upper.join("a")).unwrap();
        std::os::unix::fs::symlink(&outside, upper.join("a")).unwrap();
        assert!(check_seed_folder(&upper, "a/b").is_err());
        assert!(seed_folder(&upper, &lower, "a/b").is_err());
        assert!(seed_folder(&upper, &lower, "a/../b").is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
    }

    #[test]
    fn a_path_that_is_not_normal_is_refused() {
        assert!(host_path(Path::new("/h"), b"a/../b").is_err());
        assert!(host_path(Path::new("/h"), b"a//b").is_err());
        assert_eq!(
            host_path(Path::new("/h"), b"a/b").unwrap(),
            PathBuf::from("/h/a/b")
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folder_receives_its_files_before_mode_is_set() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        let composed = crate::compose::Composed::new(&root, vec![]);
        let image_path = dir.path().join("world.img");
        poet_vm_layer::snapshot(&composed, &image_path).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();
        let total = poet_vm_image::layer::LayerLayout::new(CAPACITY)
            .unwrap()
            .total as usize;
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, CAPACITY, 64).unwrap();
        layer.mkdir(b"mod", 0o555, NS).unwrap();
        layer.mkdir(b"mod/pkg", 0o555, NS).unwrap();
        layer.create_file(b"mod/pkg/go.mod", 0o444, NS).unwrap();
        layer
            .write(b"mod/pkg/go.mod", 0, b"module x\n", NS)
            .unwrap();
        let targets = [Target {
            at: vec![],
            host: root.clone(),
            writable: true,
            lower: None,
        }];
        write_changes(&layer.view(), &targets).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("mod/pkg/go.mod")).unwrap(),
            "module x\n"
        );
        assert_eq!(
            fs::metadata(root.join("mod/pkg"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o555
        );
        assert_eq!(
            fs::metadata(root.join("mod/pkg/go.mod"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o444
        );
        // Clean up read-only directories so tempdir drops cleanly.
        make_tree_writable(&root.join("mod"));
    }

    #[test]
    fn non_utf8_in_root_tmp_is_skipped_while_work_refuses_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let work = dir.path().join("work");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&work).unwrap();
        let composed =
            crate::compose::Composed::new(&root, vec![crate::compose::Place::new("/work", &work)]);
        let image_path = dir.path().join("world.img");
        poet_vm_layer::snapshot(&composed, &image_path).unwrap();
        let mapped = poet_vm_layer::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();
        let total = poet_vm_image::layer::LayerLayout::new(CAPACITY)
            .unwrap()
            .total as usize;
        let targets = [
            Target {
                at: vec![],
                host: root.clone(),
                writable: true,
                lower: None,
            },
            Target {
                at: b"work".to_vec(),
                host: work.clone(),
                writable: true,
                lower: None,
            },
        ];

        // Non-UTF-8 under root `/tmp/...` is skipped cleanly, while UTF-8 sibling persists.
        let mut mem = vec![0u8; total];
        let mut layer = Layer::new(&mut mem, &image, CAPACITY, 64).unwrap();
        layer.mkdir(b"tmp", 0o777, NS).unwrap();
        layer.create_file(b"tmp/ok.txt", 0o644, NS).unwrap();
        layer.write(b"tmp/ok.txt", 0, b"ok", NS).unwrap();
        layer.create_file(b"tmp/bad\xffname", 0o644, NS).unwrap();
        layer.write(b"tmp/bad\xffname", 0, b"x", NS).unwrap();
        write_changes(&layer.view(), &targets).unwrap();
        assert_eq!(fs::read_to_string(root.join("tmp/ok.txt")).unwrap(), "ok");

        // Non-UTF-8 under `/work` is still refused loudly.
        let mut mem2 = vec![0u8; total];
        let mut layer2 = Layer::new(&mut mem2, &image, CAPACITY, 64).unwrap();
        layer2.create_file(b"work/bad\xffname", 0o644, NS).unwrap();
        let err = write_changes(&layer2.view(), &targets).unwrap_err();
        assert!(err.to_string().contains("not UTF-8"), "{err}");
    }
}

//! A run's changes written to the folders they belong to (ADR nbn5): each change of the run's layer
//! against the world's image goes under the read-write grant that holds its path, or else into the
//! root folder, which is the caller's clone. A change under a read-only grant, or to a grant's own
//! folder, is dropped. A change under a layer's overlay goes into its upper folder, in the form
//! overlayfs writes (`ampoule_upper`), so the layer workspace reads it as it reads the microVM's.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use carboy::layer::{Change, LayerView};

/// A folder of the host that a part of the world is written to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The world's path it holds, without the leading `/`; empty for the root.
    pub at: Vec<u8>,
    /// The host folder.
    pub host: PathBuf,
    /// Whether the world's writes reach it.
    pub writable: bool,
    /// The lower folder, when `host` is the upper folder of a layer's overlay.
    pub lower: Option<PathBuf>,
}

/// Where a change under an overlay lies: the upper and lower folders, and its path in both.
struct Overlaid {
    upper: PathBuf,
    lower: PathBuf,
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
        let host = match host_path(&target.host, rest) {
            Ok(host) => host,
            Err(error) => {
                failure = Some(error);
                return;
            }
        };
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
        Edit::File { .. } | Edit::Symlink(..) => (2, 0),
    };
    steps.sort_by_key(order);
    let count = steps.len();
    for Step {
        host,
        change,
        overlaid,
    } in steps
    {
        if let Some(overlaid) = &overlaid {
            copy_up_parents(overlaid)?;
        }
        match change {
            Edit::Remove => {
                remove(&host)?;
                // A path the lower folder has is hidden by a whiteout; one it lacks is gone.
                if let Some(overlaid) = &overlaid {
                    if fs::symlink_metadata(overlaid.lower.join(&overlaid.rest)).is_ok() {
                        ampoule_upper::write_whiteout(&host)?;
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
                    let lower = fs::symlink_metadata(overlaid.lower.join(&overlaid.rest));
                    if replaced || lower.is_ok_and(|meta| !meta.is_dir()) {
                        ampoule_upper::set_opaque(&host)?;
                    }
                }
                set_mode(&host, mode)?;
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
                ampoule_sandbox::make_symlink(Path::new(target), &host)?;
            }
        }
    }
    Ok(count)
}

/// Makes the folders that hold a change under an overlay in its upper folder, each with the mode of
/// the lower folder at its path, as overlayfs copies a folder up.
fn copy_up_parents(overlaid: &Overlaid) -> io::Result<()> {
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
            ampoule_upper::set_opaque(&upper)?;
        }
        if let Ok(meta) = fs::metadata(overlaid.lower.join(&at)) {
            set_mode(&upper, ampoule_upper::host_permissions(&meta))?;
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
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(host),
        Ok(_) => fs::remove_file(host),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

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
    use carboy::layer::{Capacity, Layer};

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
        carboy_fs::snapshot(&composed, &image_path).unwrap();
        let mapped = carboy_fs::MappedImage::open(&image_path).unwrap();
        let image = mapped.image();
        let capacity = Capacity {
            entries: 64,
            path_bytes: 4096,
            extents: 64,
            data_pages: 64,
        };
        let total = carboy::layer::LayerLayout::new(capacity).unwrap().total as usize;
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

    #[test]
    fn a_path_that_is_not_normal_is_refused() {
        assert!(host_path(Path::new("/h"), b"a/../b").is_err());
        assert!(host_path(Path::new("/h"), b"a//b").is_err());
        assert_eq!(
            host_path(Path::new("/h"), b"a/b").unwrap(),
            PathBuf::from("/h/a/b")
        );
    }
}

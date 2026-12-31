//! The workspace and kept-copy contracts against `LayerCloner` and `LayerKept`. A layer's copy is
//! the overlay's upper folder over the caller's folder, so the cases write into it as the guest's
//! overlay does through the file-sharing server: [`Overlay`] copies up, marks the guest's modes and
//! leaves whiteouts and opaque folders, with the form in `poet-sandbox-upper`. The form's attributes are
//! written on macOS only, so the contracts run there.

#![cfg(target_os = "macos")]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use poet_sandbox::{Cloner, KeptCopies, Workspace};
use poet_sandbox_clone::{LayerCloner, LayerKept};
use poet_sandbox_testkit::command::Command;
use poet_sandbox_upper::{
    classify, host_permissions, set_opaque, set_override, write_whiteout, Upper,
};

/// The type bits of a folder and of a file.
const DIRECTORY: u32 = 0o040_000;
const FILE: u32 = 0o100_000;

/// What a command in the guest does to a layer, done to its upper folder over its lower one, as
/// overlayfs does with `redirect_dir` off.
struct Overlay {
    upper: PathBuf,
    lower: PathBuf,
}

impl Overlay {
    fn of(workspace: &dyn Workspace) -> Overlay {
        Overlay {
            upper: workspace.root().to_path_buf(),
            lower: workspace.layer().expect("a layer workspace").lower,
        }
    }

    fn kind(&self, path: &str) -> Option<Upper> {
        classify(&self.upper.join(path))
            .expect("an entry of the upper folder")
            .map(|(kind, _)| kind)
    }

    /// Whether the lower folder's entry at `path` shows through the upper folder: no folder above it
    /// in the upper folder is deleted, opaque or replaced by a file.
    fn shows_lower(&self, path: &str) -> bool {
        if fs::symlink_metadata(self.lower.join(path)).is_err() {
            return false;
        }
        ancestors(path).all(|above| match self.kind(above) {
            None | Some(Upper::Directory { opaque: false }) => true,
            Some(_) => false,
        })
    }

    /// The guest's mode of the lower entry at `path` when it shows, with `kind`'s type bits.
    fn lower_mode(&self, path: &str, kind: u32, otherwise: u32) -> u32 {
        match fs::metadata(self.lower.join(path)) {
            Ok(meta) if self.shows_lower(path) => kind | host_permissions(&meta),
            _ => otherwise,
        }
    }

    /// Makes the folder `path` in the upper folder, copied up from the lower one when it shows.
    fn copy_up_dir(&self, path: &str) -> io::Result<()> {
        let dir = self.upper.join(path);
        match self.kind(path) {
            Some(Upper::Directory { .. }) => Ok(()),
            Some(Upper::Whiteout) => {
                fs::remove_file(&dir)?;
                fs::create_dir(&dir)?;
                set_override(&dir, DIRECTORY | 0o755)?;
                set_opaque(&dir)
            }
            Some(_) => Err(io::Error::other(format!("{path} is not a folder"))),
            None if self.shows_lower(path) && !self.lower.join(path).is_dir() => {
                Err(io::Error::other(format!("{path} is not a folder")))
            }
            None => {
                fs::create_dir(&dir)?;
                set_override(&dir, self.lower_mode(path, DIRECTORY, DIRECTORY | 0o755))
            }
        }
    }

    /// Copies up every folder above `path`.
    fn copy_up_parents(&self, path: &str) -> io::Result<()> {
        ancestors(path).try_for_each(|above| self.copy_up_dir(above))
    }

    /// Removes `path`, a file or a folder: a whiteout when the lower entry shows, else the upper
    /// entry alone.
    fn remove(&self, path: &str) -> io::Result<()> {
        let entry = self.upper.join(path);
        if self.shows_lower(path) {
            self.copy_up_parents(path)?;
            write_whiteout(&entry)
        } else {
            match self.kind(path) {
                Some(Upper::Directory { .. }) => fs::remove_dir_all(entry),
                Some(Upper::Whiteout) | None => Err(io::ErrorKind::NotFound.into()),
                Some(_) => fs::remove_file(entry),
            }
        }
    }
}

/// The folders above `path`, from the top.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(at, _)| &path[..at])
}

impl Command for Overlay {
    fn write(&self, path: &str, text: &str) -> io::Result<()> {
        self.copy_up_parents(path)?;
        let file = self.upper.join(path);
        if let Some(Upper::Directory { .. }) = self.kind(path) {
            return Err(io::Error::other(format!("{path} is a folder")));
        }
        let mode = self.lower_mode(path, FILE, FILE | 0o644);
        fs::write(&file, text)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
        set_override(&file, mode)
    }

    fn remove_file(&self, path: &str) -> io::Result<()> {
        self.remove(path)
    }

    fn remove_dir_all(&self, path: &str) -> io::Result<()> {
        self.remove(path)
    }

    fn create_dir(&self, path: &str) -> io::Result<()> {
        self.copy_up_parents(path)?;
        let dir = self.upper.join(path);
        match self.kind(path) {
            Some(Upper::Whiteout) => self.copy_up_dir(path),
            Some(_) => Err(io::ErrorKind::AlreadyExists.into()),
            None if self.shows_lower(path) => Err(io::ErrorKind::AlreadyExists.into()),
            None => {
                fs::create_dir(&dir)?;
                set_override(&dir, DIRECTORY | 0o755)
            }
        }
    }

    /// A path only the upper folder has is renamed there, at once; one the lower folder has is
    /// copied and removed, as a command does when overlayfs refuses the rename.
    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        if !self.shows_lower(from) && self.kind(from).is_some() {
            self.copy_up_parents(to)?;
            return fs::rename(self.upper.join(from), self.upper.join(to));
        }
        let view = self.tree();
        let below = format!("{from}/");
        for (path, text) in view.range(from.to_string()..) {
            let rest = if path == from {
                ""
            } else if let Some(rest) = path.strip_prefix(&below) {
                rest
            } else {
                break;
            };
            let target = if rest.is_empty() {
                to.to_string()
            } else {
                format!("{to}/{rest}")
            };
            if text == "/" {
                self.create_dir(&target)?;
            } else {
                self.write(&target, text)?;
            }
        }
        self.remove(from)
    }

    fn tree(&self) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        merge("", Some(&self.upper), Some(&self.lower), &mut found);
        found
    }

    fn modified(&self, path: &str) -> io::Result<SystemTime> {
        match self.kind(path) {
            Some(Upper::File) => fs::metadata(self.upper.join(path))?.modified(),
            Some(_) => Err(io::ErrorKind::NotFound.into()),
            None => fs::metadata(self.lower.join(path))?.modified(),
        }
    }

    fn set_modified(&self, path: &str, time: SystemTime) -> io::Result<()> {
        if self.kind(path).is_none() {
            let text = fs::read_to_string(self.lower.join(path))?;
            self.write(path, &text)?;
        }
        fs::File::options()
            .write(true)
            .open(self.upper.join(path))?
            .set_modified(time)
    }
}

/// The merged view of the folder `at`: the upper folder's entries over the lower one's, without
/// what a whiteout deletes or an opaque folder hides.
fn merge(
    at: &str,
    upper: Option<&Path>,
    lower: Option<&Path>,
    found: &mut BTreeMap<String, String>,
) {
    let mut names = std::collections::BTreeSet::new();
    for dir in [upper, lower].into_iter().flatten() {
        if let Ok(entries) = fs::read_dir(dir) {
            names.extend(entries.map(|entry| entry.unwrap().file_name()));
        }
    }
    for name in names {
        let path = if at.is_empty() {
            name.to_string_lossy().into_owned()
        } else {
            format!("{at}/{}", name.to_string_lossy())
        };
        let up = upper.map(|dir| dir.join(&name));
        let low = lower.map(|dir| dir.join(&name));
        let kind = up
            .as_deref()
            .and_then(|up| classify(up).unwrap())
            .map(|(kind, _)| kind);
        match kind {
            Some(Upper::Whiteout) => {}
            Some(Upper::Directory { opaque }) => {
                found.insert(path.clone(), "/".to_string());
                let low = low.filter(|low| !opaque && low.is_dir());
                merge(&path, up.as_deref(), low.as_deref(), found);
            }
            Some(_) => {
                found.insert(path, fs::read_to_string(up.unwrap()).unwrap());
            }
            None => {
                let low = low.expect("an entry of one of the folders");
                if low.is_dir() {
                    found.insert(path.clone(), "/".to_string());
                    merge(&path, None, Some(&low), found);
                } else {
                    found.insert(path, fs::read_to_string(low).unwrap());
                }
            }
        }
    }
}

/// The layer adapter, described for the workspace contract.
struct Layers;

impl poet_sandbox_testkit::workspace_contract::Subject for Layers {
    fn cloner(&self, base: &Path) -> Box<dyn Cloner> {
        Box::new(LayerCloner::new(base))
    }

    fn command(&self, workspace: &dyn Workspace) -> Arc<dyn Command> {
        Arc::new(Overlay::of(workspace))
    }
}

/// The layer adapter, described for the kept-copy contract.
struct KeptLayers;

impl poet_sandbox_testkit::kept_contract::Subject for KeptLayers {
    fn cloner(&self, base: &Path, kept: &Path) -> Box<dyn Cloner> {
        Box::new(LayerCloner::new(base).with_kept(kept))
    }

    fn kept(&self, kept: &Path) -> Box<dyn KeptCopies> {
        Box::new(LayerKept::new(kept))
    }

    fn command(&self, workspace: &dyn Workspace) -> Arc<dyn Command> {
        Arc::new(Overlay::of(workspace))
    }
}

poet_sandbox_testkit::workspace_contract!(Layers);
poet_sandbox_testkit::kept_contract!(KeptLayers);

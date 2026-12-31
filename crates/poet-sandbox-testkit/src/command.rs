//! How a command in a sandbox writes into a copy and reads it back, for the workspace and kept-copy
//! contracts. A copy that is a folder of its own is written with plain file operations
//! ([`Folder`]); an adapter whose copy is written another way, such as an overlay's upper folder,
//! gives its own [`Command`], so every case runs against it unchanged.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What a command does to a copy, by paths relative to the copy's root, `/`-separated.
pub trait Command: Send + Sync {
    /// Writes `text` to the file at `path`, making the folders above it.
    fn write(&self, path: &str, text: &str) -> io::Result<()>;
    /// Removes the file at `path`.
    fn remove_file(&self, path: &str) -> io::Result<()>;
    /// Removes the folder at `path` and everything under it.
    fn remove_dir_all(&self, path: &str) -> io::Result<()>;
    /// Makes the folder at `path`; the folder above it is there.
    fn create_dir(&self, path: &str) -> io::Result<()>;
    /// Renames `from` to `to`, replacing a file at `to`.
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    /// Every file and folder of the copy as the command sees it: a file with its content, a folder
    /// as `/`.
    fn tree(&self) -> BTreeMap<String, String>;
    /// The modification time of the file at `path`.
    fn modified(&self, path: &str) -> io::Result<SystemTime>;
    /// Sets the modification time of the file at `path`, as a program that puts it back does.
    fn set_modified(&self, path: &str, time: SystemTime) -> io::Result<()>;

    /// The content of the file at `path`, as the command sees it; `None` when no file is there.
    fn read(&self, path: &str) -> Option<String> {
        self.tree().remove(path).filter(|text| text != "/")
    }

    /// Whether anything is at `path`, as the command sees it.
    fn exists(&self, path: &str) -> bool {
        self.tree().contains_key(path)
    }

    /// Every file of the copy with its content, as the command sees it.
    fn files(&self) -> BTreeMap<String, String> {
        self.tree()
            .into_iter()
            .filter(|(_, text)| text != "/")
            .collect()
    }
}

/// A copy that is a folder of its own, written with plain file operations.
#[derive(Debug, Clone)]
pub struct Folder(pub PathBuf);

impl Command for Folder {
    fn write(&self, path: &str, text: &str) -> io::Result<()> {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().expect("a path under the copy"))?;
        fs::write(path, text)
    }

    fn remove_file(&self, path: &str) -> io::Result<()> {
        fs::remove_file(self.0.join(path))
    }

    fn remove_dir_all(&self, path: &str) -> io::Result<()> {
        fs::remove_dir_all(self.0.join(path))
    }

    fn create_dir(&self, path: &str) -> io::Result<()> {
        fs::create_dir(self.0.join(path))
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.0.join(from), self.0.join(to))
    }

    fn tree(&self) -> BTreeMap<String, String> {
        tree(&self.0)
    }

    fn modified(&self, path: &str) -> io::Result<SystemTime> {
        fs::metadata(self.0.join(path))?.modified()
    }

    fn set_modified(&self, path: &str, time: SystemTime) -> io::Result<()> {
        fs::File::options()
            .write(true)
            .open(self.0.join(path))?
            .set_modified(time)
    }
}

/// Every file and folder under `root`, by relative path: a file with its content, a folder as `/`.
/// Nothing when `root` is not there.
pub fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, found: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.expect("an entry of the copy").path();
            let name = path
                .strip_prefix(root)
                .expect("under the root")
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                found.insert(name, "/".to_string());
                walk(root, &path, found);
            } else {
                found.insert(
                    name,
                    fs::read_to_string(&path).expect("a file of the copy reads as text"),
                );
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(root, root, &mut found);
    found
}

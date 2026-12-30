//! The [`ProjectFiles`] port of potion on the machine: the files in a project's folder.

use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use crate::core::{ProjectFiles, Read};

/// The most bytes of a project file that are read. A larger file is [`Read::Unreadable`]: the
/// project is not trusted. The largest files potion reads are lock files, and a lock file of a
/// large project is a few megabytes.
pub const MAX_FILE_BYTES: u64 = 32 << 20;

/// A project's folder on the machine.
#[derive(Debug, Clone)]
pub struct Folder {
    root: PathBuf,
}

impl Folder {
    /// The project whose root is `root`.
    pub fn new(root: impl Into<PathBuf>) -> Folder {
        Folder { root: root.into() }
    }
}

impl ProjectFiles for Folder {
    /// A name whose parts, separated by `/`, are not each one plain component (empty, `.`, `..`,
    /// a root or a separator of the system), or that is not a regular file (a folder, a missing
    /// path), is [`Read::Missing`]. A symlink to a file is followed, as the project's own tools do.
    fn read(&self, name: &str) -> Read {
        let mut path = self.root.clone();
        for part in name.split('/') {
            let mut components = Path::new(part).components();
            let plain = matches!(
                (components.next(), components.next()),
                (Some(Component::Normal(c)), None) if c == part
            );
            if !plain || part.contains('\\') {
                return Read::Missing;
            }
            path.push(part);
        }
        if !path.is_file() {
            return Read::Missing;
        }
        let Ok(file) = File::open(&path) else {
            return Read::Unreadable;
        };
        let mut bytes = Vec::new();
        match file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes) {
            Ok(n) if n as u64 <= MAX_FILE_BYTES => Read::Bytes(bytes),
            _ => Read::Unreadable,
        }
    }
}

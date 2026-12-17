//! What a world's guest is shown of the caller's folder: all of it but the caches the build tools
//! leave there and the paths the policy names. A Linux guest cannot use what a macOS build left in
//! `target/`, the session counts its changes only as ignored, and a world packs every byte it shows
//! into its image, so showing it costs time and counts against the image's size.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::{IgnoreFile, IgnoreRules, Kind};

/// The name of the file that marks a folder as a cache, by the Cache Directory Tagging
/// Specification, which `cargo` follows for `target/`.
const CACHE_TAG: &str = "CACHEDIR.TAG";

/// The first bytes of a cache tag, which the specification fixes.
const CACHE_SIGNATURE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

/// The policy's words about what the guest is not shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hide {
    /// Paths reviewed even when the project's ignore rules cover them, in their syntax. A cache
    /// among them is shown.
    pub review: Vec<String>,
    /// Paths the guest is never shown, in the ignore files' syntax.
    pub skip: Vec<String>,
}

/// Decides, for a folder of the caller's, which of its paths the guest is not shown: a path the
/// policy skips, and a folder that the project's ignore rules cover, that no `review` pattern
/// names, and that is tagged as a cache.
pub struct Unseen {
    root: PathBuf,
    review: Vec<String>,
    skip: IgnoreRules,
    /// The text of each `.gitignore` read, by its folder; `None` when it has none.
    texts: Mutex<HashMap<PathBuf, Option<String>>>,
}

impl Unseen {
    /// The decision for the folder `root`, with what the policy says.
    pub fn new(root: impl Into<PathBuf>, hide: &Hide) -> Unseen {
        let skip = IgnoreRules::new(
            &[IgnoreFile {
                dir: PathBuf::new(),
                text: hide.skip.join("\n"),
            }],
            &[],
        );
        Unseen {
            root: root.into(),
            review: hide.review.clone(),
            skip,
            texts: Mutex::new(HashMap::new()),
        }
    }

    /// Whether the guest is not shown `path`, relative to the folder, which is of kind `kind`: it,
    /// or a folder it is in, is not shown.
    pub fn hides(&self, path: &Path, kind: Kind) -> bool {
        let names: Vec<_> = path.components().collect();
        let mut prefix = PathBuf::new();
        for (at, name) in names.iter().enumerate() {
            prefix.push(name);
            let last = at + 1 == names.len();
            let kind = if last { kind } else { Kind::Directory };
            if self.hides_itself(&prefix, kind) {
                return true;
            }
        }
        false
    }

    /// Whether the guest is not shown `path` itself, not asking about the folders it is in: what a
    /// listing of a shown folder needs for each entry.
    pub fn hides_itself(&self, path: &Path, kind: Kind) -> bool {
        if self.skip.ignores(path, kind) {
            return true;
        }
        kind == Kind::Directory && self.is_cache(path) && self.project_rules(path).hides(path, kind)
    }

    /// Whether the folder `path` holds a cache tag.
    fn is_cache(&self, path: &Path) -> bool {
        let Ok(mut tag) = fs::File::open(self.root.join(path).join(CACHE_TAG)) else {
            return false;
        };
        let mut start = [0u8; CACHE_SIGNATURE.len()];
        tag.read_exact(&mut start).is_ok() && start == CACHE_SIGNATURE
    }

    /// The project's ignore rules that speak of `path`: `.git/info/exclude`, then each
    /// `.gitignore` of the folders above it.
    fn project_rules(&self, path: &Path) -> IgnoreRules {
        let mut files = vec![];
        if let Some(text) = self.read(Path::new(".git/info/exclude")) {
            files.push(IgnoreFile {
                dir: PathBuf::new(),
                text,
            });
        }
        for folder in path.ancestors().skip(1) {
            if let Some(text) = self.read(&folder.join(".gitignore")) {
                files.push(IgnoreFile {
                    dir: folder.to_path_buf(),
                    text,
                });
            }
        }
        IgnoreRules::new(&files, &self.review)
    }

    /// The text of the file `path` of the folder, when it is a file, read once.
    fn read(&self, path: &Path) -> Option<String> {
        let mut texts = self.texts.lock().unwrap_or_else(|p| p.into_inner());
        texts
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let path = self.root.join(path);
                fs::symlink_metadata(&path)
                    .ok()
                    .filter(fs::Metadata::is_file)
                    .and_then(|_| fs::read(&path).ok())
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(folder: &Path) {
        fs::create_dir_all(folder).unwrap();
        fs::write(
            folder.join(CACHE_TAG),
            format!("{}\n# a cache\n", String::from_utf8_lossy(CACHE_SIGNATURE)),
        )
        .unwrap();
    }

    fn project(ignore: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".gitignore"), ignore).unwrap();
        dir
    }

    fn unseen(dir: &tempfile::TempDir, review: &[&str], skip: &[&str]) -> Unseen {
        let words = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        Unseen::new(
            dir.path(),
            &Hide {
                review: words(review),
                skip: words(skip),
            },
        )
    }

    #[test]
    fn an_ignored_folder_tagged_as_a_cache_is_not_shown() {
        let dir = project("target/\n");
        tag(&dir.path().join("target"));
        let view = unseen(&dir, &[], &[]);
        assert!(view.hides(Path::new("target"), Kind::Directory));
        assert!(view.hides(Path::new("target/debug/app"), Kind::File));
        assert!(!view.hides(Path::new("src"), Kind::Directory));
    }

    #[test]
    fn a_folder_with_no_tag_or_a_wrong_one_is_shown_though_ignored() {
        let dir = project("target/\nnode_modules/\n");
        fs::create_dir_all(dir.path().join("target")).unwrap();
        fs::create_dir_all(dir.path().join("node_modules")).unwrap();
        fs::write(
            dir.path().join("node_modules").join(CACHE_TAG),
            "Signature: 0\n",
        )
        .unwrap();
        let view = unseen(&dir, &[], &[]);
        assert!(!view.hides(Path::new("target"), Kind::Directory));
        assert!(!view.hides(Path::new("node_modules"), Kind::Directory));
    }

    #[test]
    fn a_tagged_folder_the_project_does_not_ignore_is_shown() {
        let dir = project("");
        tag(&dir.path().join("out"));
        let view = unseen(&dir, &[], &[]);
        assert!(!view.hides(Path::new("out"), Kind::Directory));
    }

    #[test]
    fn a_review_pattern_shows_a_cache() {
        let dir = project("target/\n");
        tag(&dir.path().join("target"));
        let view = unseen(&dir, &["target/"], &[]);
        assert!(!view.hides(Path::new("target"), Kind::Directory));
    }

    #[test]
    fn a_cache_in_a_folder_is_found_by_that_folders_ignore_file() {
        let dir = project("");
        fs::create_dir_all(dir.path().join("crates/a")).unwrap();
        fs::write(dir.path().join("crates/a/.gitignore"), "/target/\n").unwrap();
        tag(&dir.path().join("crates/a/target"));
        tag(&dir.path().join("crates/b/target"));
        let view = unseen(&dir, &[], &[]);
        assert!(view.hides(Path::new("crates/a/target"), Kind::Directory));
        assert!(!view.hides(Path::new("crates/b/target"), Kind::Directory));
    }

    #[test]
    fn a_skip_pattern_hides_a_path_whether_or_not_it_is_ignored() {
        let dir = project("");
        fs::create_dir_all(dir.path().join("repos/x")).unwrap();
        let view = unseen(&dir, &[], &["repos/", "*.bak"]);
        assert!(view.hides(Path::new("repos"), Kind::Directory));
        assert!(view.hides(Path::new("repos/x/lib.rs"), Kind::File));
        assert!(view.hides(Path::new("a/old.bak"), Kind::File));
        assert!(!view.hides(Path::new("src/lib.rs"), Kind::File));
    }

    #[test]
    fn a_review_pattern_does_not_show_a_skipped_path() {
        let dir = project("");
        let view = unseen(&dir, &["repos/"], &["repos/"]);
        assert!(view.hides(Path::new("repos"), Kind::Directory));
    }
}

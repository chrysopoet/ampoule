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
    /// Hide ignored project paths unless reviewed.
    pub skip_ignored: bool,
}

/// How many of the biggest entries [`Unseen::weigh`] names.
const LARGEST: usize = 3;

/// A folder that shows the guest more than a limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heavy {
    /// The bytes shown: more than the limit.
    pub shown: u64,
    /// The biggest entries of the folder by the bytes shown under each, biggest first.
    pub largest: Vec<(PathBuf, u64)>,
}

/// Decides, for a folder of the caller's, which of its paths the guest is not shown: a path the
/// policy skips, and regenerable folders or ignored tagged caches outside explicit review.
pub struct Unseen {
    root: PathBuf,
    review: Vec<String>,
    skip: IgnoreRules,
    skip_ignored: bool,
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
            skip_ignored: hide.skip_ignored,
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
        if self.skip_ignored {
            let rules = self.project_rules(path);
            let folder = kind == Kind::Directory;
            let hidden = rules.outside_review(path, kind)
                && (rules.ignores(path, kind)
                    || path
                        .ancestors()
                        .skip(usize::from(!folder))
                        .any(|parent| self.regenerable(parent)));
            return hidden && !(folder && self.has_reviewed_entry(path, &rules));
        }
        if kind != Kind::Directory {
            return false;
        }
        if self.regenerable(path) {
            return self.project_rules(path).outside_review(path, kind);
        }
        self.is_cache(path) && self.project_rules(path).hides(path, kind)
    }

    /// Keep a route to an explicitly reviewed input inside an ignored folder.
    /// Each child is still checked separately when packing the folder.
    fn has_reviewed_entry(&self, path: &Path, rules: &IgnoreRules) -> bool {
        if self.review.is_empty() {
            return false;
        }
        let mut pending = vec![path.to_owned()];
        while let Some(folder) = pending.pop() {
            let Ok(entries) = fs::read_dir(self.root.join(&folder)) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ty) = entry.file_type() else {
                    continue;
                };
                let child = folder.join(entry.file_name());
                let kind = if ty.is_dir() {
                    Kind::Directory
                } else if ty.is_symlink() {
                    Kind::Symlink
                } else if ty.is_file() {
                    Kind::File
                } else {
                    continue;
                };
                if self.skip.ignores(&child, kind) {
                    continue;
                }
                if !rules.outside_review(&child, kind) {
                    return true;
                }
                if ty.is_dir() {
                    pending.push(child);
                }
            }
        }
        false
    }

    fn regenerable(&self, path: &Path) -> bool {
        let marker = match path.file_name().and_then(|name| name.to_str()) {
            Some("__pycache__") => return true,
            Some("target") => self.root.join(path).with_file_name("Cargo.toml"),
            Some(".venv") => self.root.join(path).join("pyvenv.cfg"),
            _ => return false,
        };
        fs::symlink_metadata(marker).is_ok_and(|meta| meta.is_file())
    }

    /// What the guest is shown of the folder when it is more than `limit` bytes: the bytes of
    /// every file and link shown, and its biggest top-level entries. `None` when it is `limit` or
    /// less. An entry that cannot be read counts as nothing: the pack that needs it fails with its
    /// own error.
    pub fn weigh(&self, limit: u64) -> Option<Heavy> {
        let mut total = 0;
        if self.add(Path::new(""), &mut total, limit) {
            return None;
        }
        let mut parts: Vec<(PathBuf, u64)> = vec![];
        let mut shown = 0;
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let path = PathBuf::from(entry.file_name());
            let mut bytes = 0;
            self.add_entry(&entry, &path, &mut bytes, u64::MAX);
            shown += bytes;
            parts.push((path, bytes));
        }
        parts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        parts.truncate(LARGEST);
        Some(Heavy {
            shown: shown.max(limit.saturating_add(1)),
            largest: parts,
        })
    }

    /// Adds the bytes shown under the folder `dir` to `total`; `false` once it is past `limit`.
    fn add(&self, dir: &Path, total: &mut u64, limit: u64) -> bool {
        for entry in fs::read_dir(self.root.join(dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = dir.join(entry.file_name());
            if !self.add_entry(&entry, &path, total, limit) {
                return false;
            }
        }
        true
    }

    /// Adds the bytes shown of one entry, `path` in the folder; `false` once past `limit`.
    fn add_entry(&self, entry: &fs::DirEntry, path: &Path, total: &mut u64, limit: u64) -> bool {
        let Ok(meta) = entry.metadata() else {
            return true;
        };
        let kind = if meta.is_dir() {
            Kind::Directory
        } else if meta.is_symlink() {
            Kind::Symlink
        } else {
            Kind::File
        };
        if self.hides_itself(path, kind) {
            return true;
        }
        if kind == Kind::Directory {
            return self.add(path, total, limit);
        }
        *total = total.saturating_add(meta.len());
        *total <= limit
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
                skip_ignored: false,
            },
        )
    }

    #[test]
    fn hiding_ignored_inputs_is_optional_and_respects_review_and_skip() {
        let dir = project("build/\n.env\n*.tmp\n");
        fs::create_dir(dir.path().join("build")).unwrap();
        fs::write(dir.path().join("build/input"), "required").unwrap();
        fs::create_dir(dir.path().join("__pycache__")).unwrap();
        fs::write(dir.path().join("__pycache__/input"), "required").unwrap();
        let ordinary = unseen(&dir, &[], &[]);
        assert!(!ordinary.hides(Path::new(".env"), Kind::File));
        let view = Unseen::new(
            dir.path(),
            &Hide {
                skip_ignored: true,
                review: vec!["*/input".into(), "keep.tmp".into(), "secret.tmp".into()],
                skip: vec!["secret.tmp".into()],
            },
        );
        assert!(view.hides(Path::new(".env"), Kind::File));
        assert!(view.hides(Path::new("x.tmp"), Kind::Symlink));
        assert!(!view.hides(Path::new("keep.tmp"), Kind::File));
        assert!(view.hides(Path::new("secret.tmp"), Kind::File));
        assert!(!view.hides(Path::new("build/input"), Kind::File));
        assert!(view.hides(Path::new("build/other"), Kind::File));
        assert!(!view.hides(Path::new("__pycache__/input"), Kind::File));
        assert!(view.hides(Path::new("__pycache__/other"), Kind::File));
    }

    #[test]
    fn a_target_needs_a_manifest_in_its_own_parent() {
        let dir = project("");
        fs::create_dir_all(dir.path().join("pkg/target")).unwrap();
        fs::write(dir.path().join("Cargo.toml"), "").unwrap();
        let path = Path::new("pkg/target");
        assert!(!unseen(&dir, &[], &[]).hides(path, Kind::Directory));
        fs::write(dir.path().join("pkg/Cargo.toml"), "").unwrap();
        assert!(unseen(&dir, &[], &[]).hides(path, Kind::Directory));
        assert!(!unseen(&dir, &["target/"], &[]).hides(path, Kind::Directory));
    }

    #[test]
    fn python_bytecode_folders_are_hidden_but_files_are_shown() {
        let dir = project("");
        let view = unseen(&dir, &[], &[]);
        let path = Path::new("pkg/__pycache__");
        assert!(view.hides(path, Kind::Directory));
        assert!(!view.hides(path, Kind::File));
        assert!(!view.hides(Path::new("pkg/__pycache__old"), Kind::Directory));
    }

    #[test]
    fn a_virtual_environment_needs_a_regular_configuration_file() {
        let dir = project(".venv/\n");
        let path = Path::new(".venv");
        let cfg = dir.path().join(path).join("pyvenv.cfg");
        fs::create_dir(dir.path().join(path)).unwrap();
        assert!(!unseen(&dir, &[], &[]).hides(path, Kind::Directory));
        fs::create_dir(&cfg).unwrap();
        assert!(!unseen(&dir, &[], &[]).hides(path, Kind::Directory));
        fs::remove_dir(&cfg).unwrap();
        fs::write(cfg, "home = /usr").unwrap();
        assert!(unseen(&dir, &[], &[]).hides(path, Kind::Directory));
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

    fn sized(dir: &tempfile::TempDir, path: &str, bytes: u64) {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::File::create(path).unwrap().set_len(bytes).unwrap();
    }

    #[test]
    fn a_folder_within_the_limit_is_not_heavy() {
        let dir = project("");
        sized(&dir, "a/one", 600);
        sized(&dir, "two", 400);
        assert_eq!(unseen(&dir, &[], &[]).weigh(1000), None);
    }

    #[test]
    fn a_folder_past_the_limit_names_its_biggest_entries() {
        let dir = project("");
        sized(&dir, "repos/x/big", 5000);
        sized(&dir, "docs/a", 300);
        sized(&dir, "src/b", 200);
        sized(&dir, "c", 100);
        sized(&dir, "d", 50);
        let heavy = unseen(&dir, &[], &[]).weigh(1000).unwrap();
        assert_eq!(heavy.shown, 5650);
        let names: Vec<_> = heavy
            .largest
            .iter()
            .map(|(p, _)| p.to_str().unwrap())
            .collect();
        assert_eq!(names, ["repos", "docs", "src"]);
        assert_eq!(heavy.largest[0].1, 5000);
    }

    #[test]
    fn what_the_guest_is_not_shown_does_not_weigh() {
        let dir = project("target/\n");
        tag(&dir.path().join("target"));
        sized(&dir, "target/big", 5000);
        sized(&dir, "repos/big", 5000);
        sized(&dir, "src/a", 10);
        assert_eq!(unseen(&dir, &[], &["repos/"]).weigh(1000), None);
        assert!(unseen(&dir, &["target/"], &["repos/"])
            .weigh(1000)
            .is_some());
    }

    #[test]
    fn a_review_pattern_does_not_show_a_skipped_path() {
        let dir = project("");
        let view = unseen(&dir, &["repos/"], &["repos/"]);
        assert!(view.hides(Path::new("repos"), Kind::Directory));
    }
}

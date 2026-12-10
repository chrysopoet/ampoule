//! What a run changed in its copy of the workspace, and the rules that find it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::workspace::Refusal;
use crate::Error;

/// When a file last changed, as the system keeps it. A program cannot set it, so a file whose
/// modification time was put back is still found. Where a system gives no change time, an adapter
/// uses the modification time and says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    /// Whole seconds since the Unix epoch.
    pub seconds: i64,
    /// The nanoseconds after those seconds.
    pub nanoseconds: u32,
}

/// What kind of entry a path is (ADR 0045).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A regular file, empty or not.
    File,
    /// A symbolic link, which is not followed.
    Symlink,
    /// A directory, empty or not. It is added or deleted, never changed: its change time moves
    /// whenever an entry in it is added or removed, so it is compared by being there and by kind.
    Directory,
}

impl Kind {
    /// The name of the kind in JSON: `file`, `symlink` or `directory`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::File => "file",
            Kind::Symlink => "symlink",
            Kind::Directory => "directory",
        }
    }
}

/// One file, link or directory of a folder, as a [`Snapshot`] records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// What it is.
    pub kind: Kind,
    /// When it last changed.
    pub changed: Stamp,
}

impl Entry {
    /// Whether `self` and `other` are the same entry for a changeset: the same kind, and for a file
    /// or a link the same change time. A directory's change time is not compared (ADR 0045).
    pub fn same_as(&self, other: &Entry) -> bool {
        self.kind == other.kind && (self.kind == Kind::Directory || self.changed == other.changed)
    }
}

/// The files, links and directories of a folder at one moment, by path relative to the folder. The
/// folder itself is not an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    entries: BTreeMap<PathBuf, Entry>,
}

impl Snapshot {
    /// An empty snapshot.
    pub fn new() -> Snapshot {
        Snapshot::default()
    }

    /// Records `entry` at `path`, relative to the folder. A path recorded twice keeps the last.
    pub fn insert(&mut self, path: impl Into<PathBuf>, entry: Entry) {
        self.entries.insert(path.into(), entry);
    }

    /// The entry at `path`, if there is one.
    pub fn get(&self, path: &Path) -> Option<&Entry> {
        self.entries.get(path)
    }

    /// Records `entry` at `path`, or removes what is recorded there when it is `None` (ADR 0046:
    /// a starting point moves one path at a time).
    pub fn set(&mut self, path: impl Into<PathBuf>, entry: Option<Entry>) {
        let path = path.into();
        match entry {
            Some(entry) => {
                self.entries.insert(path, entry);
            }
            None => {
                self.entries.remove(&path);
            }
        }
    }

    /// Every entry strictly below the directory `path`, in path order.
    pub fn below<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = (&'a Path, &'a Entry)> + 'a {
        self.entries
            .range::<Path, _>((std::ops::Bound::Excluded(path), std::ops::Bound::Unbounded))
            .take_while(move |(entry, _)| entry.starts_with(path))
            .filter(move |(entry, _)| entry.as_path() != path)
            .map(|(entry, value)| (entry.as_path(), value))
    }

    /// Every entry, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&Path, &Entry)> {
        self.entries
            .iter()
            .map(|(path, entry)| (path.as_path(), entry))
    }

    /// How many entries there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One path of a changeset and what it is: after the change for an added or changed path, before it
/// for a deleted one (ADR 0045).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Change {
    /// The path, relative to the folder.
    pub path: PathBuf,
    /// What the path is.
    pub kind: Kind,
}

impl Change {
    /// A change of `path`, which is of kind `kind`.
    pub fn new(path: impl Into<PathBuf>, kind: Kind) -> Change {
        Change {
            path: path.into(),
            kind,
        }
    }

    /// A change of the file `path`.
    pub fn file(path: impl Into<PathBuf>) -> Change {
        Change::new(path, Kind::File)
    }

    /// A change of the directory `path`.
    pub fn directory(path: impl Into<PathBuf>) -> Change {
        Change::new(path, Kind::Directory)
    }
}

/// The files, links and directories a run added, changed and deleted, each list in path order. A
/// rename is a delete and an add.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changeset {
    /// Paths that are there now and were not before.
    pub added: Vec<Change>,
    /// Paths that were there and changed (or became another kind).
    pub changed: Vec<Change>,
    /// Paths that were there and are gone.
    pub deleted: Vec<Change>,
}

impl Changeset {
    /// What changed from `before` to `after`. A file or link is changed when its kind or its change
    /// time differs, never by its content or modification time, which a program can put back. A
    /// directory is changed only when it becomes another kind ([`Entry::same_as`]).
    pub fn between(before: &Snapshot, after: &Snapshot) -> Changeset {
        let mut set = Changeset::default();
        for (path, entry) in after.iter() {
            match before.get(path) {
                None => set.added.push(Change::new(path, entry.kind)),
                Some(was) if !was.same_as(entry) => set.changed.push(Change::new(path, entry.kind)),
                Some(_) => {}
            }
        }
        for (path, entry) in before.iter() {
            if after.get(path).is_none() {
                set.deleted.push(Change::new(path, entry.kind));
            }
        }
        set
    }

    /// Every path it lists, added, changed and deleted.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.added
            .iter()
            .chain(&self.changed)
            .chain(&self.deleted)
            .map(|change| change.path.as_path())
    }

    /// The changes that are both in `self` and in `wanted`, by path; the kind is `self`'s. Both are
    /// in path order, as every changeset is.
    pub fn only(&self, wanted: &Changeset) -> Changeset {
        let keep = |mine: &[Change], theirs: &[Change]| -> Vec<Change> {
            mine.iter()
                .filter(|change| {
                    theirs
                        .binary_search_by(|other| other.path.cmp(&change.path))
                        .is_ok()
                })
                .cloned()
                .collect()
        };
        Changeset {
            added: keep(&self.added, &wanted.added),
            changed: keep(&self.changed, &wanted.changed),
            deleted: keep(&self.deleted, &wanted.deleted),
        }
    }

    /// The number of paths it lists.
    pub fn len(&self) -> usize {
        self.added.len() + self.changed.len() + self.deleted.len()
    }

    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.deleted.is_empty()
    }

    /// Splits this changeset by what the folder allows (ADR 0054). `recorded` is the folder when the
    /// copy was made, and `current` is it now. A path is refused when something else added, changed
    /// or deleted it meanwhile, and a directory the changeset deletes, or turns into a file or a
    /// link, is refused when it holds in `current` anything this changeset does not delete (ADR
    /// 0045): an apply never removes what the copy did not see. The refused paths are returned with
    /// their errors, in path order, and the changeset left holds every other path.
    pub fn split_applicable(
        &self,
        recorded: &Snapshot,
        current: &Snapshot,
    ) -> (Changeset, Vec<Refusal>) {
        let untouched = |path: &Path| match (recorded.get(path), current.get(path)) {
            (None, None) => true,
            (Some(was), Some(now)) => was.same_as(now),
            _ => false,
        };
        let mut refusals: Vec<Refusal> = self
            .paths()
            .filter(|path| !untouched(path))
            .map(|path| Refusal {
                path: path.to_path_buf(),
                error: Error::WorkspaceChanged {
                    path: path.to_path_buf(),
                },
            })
            .collect();
        let deleted = |path: &Path| {
            self.deleted
                .binary_search_by(|change| change.path.as_path().cmp(path))
                .is_ok()
        };
        let emptied = self.deleted.iter().chain(
            self.changed
                .iter()
                .filter(|change| change.kind != Kind::Directory),
        );
        for change in emptied {
            if refusals.iter().any(|refusal| refusal.path == change.path) {
                continue;
            }
            let was_directory = current
                .get(&change.path)
                .is_some_and(|entry| entry.kind == Kind::Directory);
            if !was_directory {
                continue;
            }
            if let Some((left, _)) = current.below(&change.path).find(|(path, _)| !deleted(path)) {
                refusals.push(Refusal {
                    path: change.path.clone(),
                    error: Error::WorkspaceChanged {
                        path: left.to_path_buf(),
                    },
                });
            }
        }
        refusals.sort_by(|a, b| a.path.cmp(&b.path));
        let refused = |path: &Path| {
            refusals
                .iter()
                .any(|refusal| refusal.path.as_path() == path)
        };
        let keep = |list: &[Change]| -> Vec<Change> {
            list.iter()
                .filter(|change| !refused(&change.path))
                .cloned()
                .collect()
        };
        let left = Changeset {
            added: keep(&self.added),
            changed: keep(&self.changed),
            deleted: keep(&self.deleted),
        };
        (left, refusals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Entry {
        Entry {
            kind: Kind::File,
            changed: Stamp {
                seconds,
                nanoseconds: 0,
            },
        }
    }

    fn snapshot(entries: &[(&str, Entry)]) -> Snapshot {
        let mut snapshot = Snapshot::new();
        for (path, entry) in entries {
            snapshot.insert(*path, *entry);
        }
        snapshot
    }

    fn paths(list: &[&str]) -> Vec<Change> {
        list.iter().map(|path| Change::file(*path)).collect()
    }

    fn dir() -> Entry {
        Entry {
            kind: Kind::Directory,
            ..at(1)
        }
    }

    #[test]
    fn nothing_changes_when_every_entry_is_the_same() {
        let before = snapshot(&[("a", at(1)), ("b/c", at(2))]);
        assert!(Changeset::between(&before, &before.clone()).is_empty());
    }

    #[test]
    fn added_changed_and_deleted_are_told_apart() {
        let before = snapshot(&[("keep", at(1)), ("edit", at(1)), ("gone", at(1))]);
        let after = snapshot(&[("keep", at(1)), ("edit", at(2)), ("new", at(3))]);
        let set = Changeset::between(&before, &after);
        assert_eq!(set.added, paths(&["new"]));
        assert_eq!(set.changed, paths(&["edit"]));
        assert_eq!(set.deleted, paths(&["gone"]));
    }

    #[test]
    fn a_change_of_kind_is_a_change() {
        let link = Entry {
            kind: Kind::Symlink,
            ..at(1)
        };
        let set = Changeset::between(&snapshot(&[("a", at(1))]), &snapshot(&[("a", link)]));
        assert_eq!(set.changed, vec![Change::new("a", Kind::Symlink)]);
    }

    #[test]
    fn a_change_of_nanoseconds_alone_is_a_change() {
        let mut later = at(1);
        later.changed.nanoseconds = 1;
        let set = Changeset::between(&snapshot(&[("a", at(1))]), &snapshot(&[("a", later)]));
        assert_eq!(set.changed, paths(&["a"]));
    }

    #[test]
    fn a_rename_is_a_delete_and_an_add() {
        let set = Changeset::between(&snapshot(&[("old", at(1))]), &snapshot(&[("new", at(1))]));
        assert_eq!((set.added, set.deleted), (paths(&["new"]), paths(&["old"])));
        assert!(set.changed.is_empty());
    }

    #[test]
    fn a_changeset_applies_when_the_folder_is_as_it_was() {
        let recorded = snapshot(&[("a", at(1))]);
        let set = Changeset {
            added: paths(&["new"]),
            changed: paths(&["a"]),
            deleted: vec![],
        };
        assert!(set
            .split_applicable(&recorded, &recorded.clone())
            .1
            .is_empty());
    }

    #[test]
    fn a_changeset_is_refused_when_a_path_it_touches_changed_meanwhile() {
        let recorded = snapshot(&[("edit", at(1)), ("gone", at(1))]);
        let set = Changeset {
            added: paths(&["new"]),
            changed: paths(&["edit"]),
            deleted: paths(&["gone"]),
        };
        let refused = |current: Snapshot| match set.split_applicable(&recorded, &current).1.first()
        {
            Some(Refusal {
                error: Error::WorkspaceChanged { path },
                ..
            }) => path.clone(),
            other => panic!("{other:?}"),
        };
        let base = [("edit", at(1)), ("gone", at(1))];
        let mut edited = base;
        edited[0].1 = at(2);
        assert_eq!(refused(snapshot(&edited)), PathBuf::from("edit"));
        assert_eq!(refused(snapshot(&[("edit", at(1))])), PathBuf::from("gone"));
        let mut taken = snapshot(&base);
        taken.insert("new", at(5));
        assert_eq!(refused(taken), PathBuf::from("new"));
    }

    #[test]
    fn a_path_the_changeset_does_not_touch_may_change() {
        let recorded = snapshot(&[("a", at(1)), ("other", at(1))]);
        let current = snapshot(&[("a", at(1)), ("other", at(9))]);
        let set = Changeset {
            changed: paths(&["a"]),
            ..Changeset::default()
        };
        assert!(set.split_applicable(&recorded, &current).1.is_empty());
    }

    #[test]
    fn an_empty_directory_made_or_removed_is_a_change() {
        let before = snapshot(&[("old", dir())]);
        let after = snapshot(&[("build", dir())]);
        let set = Changeset::between(&before, &after);
        assert_eq!(set.added, vec![Change::directory("build")]);
        assert_eq!(set.deleted, vec![Change::directory("old")]);
    }

    #[test]
    fn a_directory_is_never_changed_because_an_entry_in_it_changed() {
        let mut later = dir();
        later.changed.seconds = 9;
        let before = snapshot(&[("src", dir()), ("src/a", at(1))]);
        let after = snapshot(&[("src", later), ("src/a", at(2)), ("src/b", at(3))]);
        let set = Changeset::between(&before, &after);
        assert_eq!(set.changed, paths(&["src/a"]));
        assert_eq!(set.added, paths(&["src/b"]));
    }

    #[test]
    fn a_directory_that_becomes_a_file_is_changed_with_its_new_kind() {
        let set = Changeset::between(&snapshot(&[("a", dir())]), &snapshot(&[("a", at(1))]));
        assert_eq!(set.changed, paths(&["a"]));
        let set = Changeset::between(&snapshot(&[("a", at(1))]), &snapshot(&[("a", dir())]));
        assert_eq!(set.changed, vec![Change::directory("a")]);
    }

    #[test]
    fn a_removed_tree_lists_its_directories_and_files() {
        let before = snapshot(&[("old", dir()), ("old/f", at(1)), ("old/sub", dir())]);
        let set = Changeset::between(&before, &Snapshot::new());
        assert_eq!(
            set.deleted,
            vec![
                Change::directory("old"),
                Change::file("old/f"),
                Change::directory("old/sub")
            ]
        );
    }

    #[test]
    fn a_deleted_directory_that_holds_what_the_copy_did_not_see_is_refused() {
        let recorded = snapshot(&[("old", dir()), ("old/f", at(1))]);
        let set = Changeset {
            deleted: vec![Change::directory("old"), Change::file("old/f")],
            ..Changeset::default()
        };
        assert!(set
            .split_applicable(&recorded, &recorded.clone())
            .1
            .is_empty());
        let mut current = recorded.clone();
        current.insert("old/mine", at(5));
        let refusals = set.split_applicable(&recorded, &current).1;
        match refusals.first().map(|refusal| &refusal.error) {
            Some(Error::WorkspaceChanged { path }) => assert_eq!(path, &PathBuf::from("old/mine")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_deleted_directory_whose_files_are_left_out_of_the_apply_is_refused() {
        let recorded = snapshot(&[("old", dir()), ("old/f", at(1))]);
        let set = Changeset {
            deleted: vec![Change::directory("old")],
            ..Changeset::default()
        };
        let refusals = set.split_applicable(&recorded, &recorded.clone()).1;
        match refusals.first().map(|refusal| &refusal.error) {
            Some(Error::WorkspaceChanged { path }) => assert_eq!(path, &PathBuf::from("old/f")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn below_lists_only_what_is_inside_a_directory() {
        let shot = snapshot(&[
            ("a", dir()),
            ("a b", at(1)),
            ("a/x", at(1)),
            ("a/y/z", at(1)),
            ("ab", at(1)),
        ]);
        let inside: Vec<&Path> = shot.below(Path::new("a")).map(|(path, _)| path).collect();
        assert_eq!(inside, vec![Path::new("a/x"), Path::new("a/y/z")]);
    }

    #[test]
    fn only_keeps_by_path() {
        let set = Changeset {
            added: vec![Change::directory("d"), Change::file("d/f")],
            ..Changeset::default()
        };
        let wanted = Changeset {
            added: paths(&["d/f"]),
            ..Changeset::default()
        };
        assert_eq!(set.only(&wanted).added, paths(&["d/f"]));
    }
}

/// The text of a path relative to a folder, the same on every system: its parts joined by `/`, so a
/// receipt, a list of changes and a refusal name a file the same way on macOS, Linux and Windows
/// (ADR 0078). A part that is not a name (`.`, `..`, a root) is left out.
pub fn relative_text(path: &std::path::Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    parts.join("/")
}

#[cfg(test)]
mod relative_text_tests {
    use super::relative_text;
    use std::path::Path;

    /// ADR 0078: the same file has the same name on every system, whatever its separators.
    #[test]
    fn a_relative_path_is_named_with_slashes_on_every_system() {
        assert_eq!(relative_text(Path::new("src/main.rs")), "src/main.rs");
        assert_eq!(
            relative_text(&Path::new("src").join("main.rs")),
            "src/main.rs"
        );
        assert_eq!(relative_text(Path::new("a")), "a");
    }
}

//! What a run changed in its copy of the workspace, and the rules that find it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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

/// What kind of entry a path is. Directories are not entries: a directory exists while a file in it
/// does, and an empty one is not tracked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A regular file, empty or not.
    File,
    /// A symbolic link, which is not followed.
    Symlink,
}

/// One file or link of a folder, as a [`Snapshot`] records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// What it is.
    pub kind: Kind,
    /// When it last changed.
    pub changed: Stamp,
}

/// The files and links of a folder at one moment, by path relative to the folder.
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

/// The files a run added, changed and deleted, each list in path order. A rename is a delete and an
/// add.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changeset {
    /// Paths that are there now and were not before.
    pub added: Vec<PathBuf>,
    /// Paths that were there and changed (or became another kind).
    pub changed: Vec<PathBuf>,
    /// Paths that were there and are gone.
    pub deleted: Vec<PathBuf>,
}

impl Changeset {
    /// What changed from `before` to `after`. A path is changed when its kind or its change time
    /// differs, never by its content or modification time, which a program can put back.
    pub fn between(before: &Snapshot, after: &Snapshot) -> Changeset {
        let mut set = Changeset::default();
        for (path, entry) in after.iter() {
            match before.get(path) {
                None => set.added.push(path.to_path_buf()),
                Some(was) if was != entry => set.changed.push(path.to_path_buf()),
                Some(_) => {}
            }
        }
        for (path, _) in before.iter() {
            if after.get(path).is_none() {
                set.deleted.push(path.to_path_buf());
            }
        }
        set
    }

    /// The changes that are both in `self` and in `wanted`. Both are in path order, as every
    /// changeset is.
    pub fn only(&self, wanted: &Changeset) -> Changeset {
        let keep = |mine: &[PathBuf], theirs: &[PathBuf]| -> Vec<PathBuf> {
            mine.iter()
                .filter(|path| theirs.binary_search(path).is_ok())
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

    /// Whether this changeset may still be applied to a folder. `recorded` is that folder when the
    /// copy was made, and `current` is it now. It may not when a path it touches is not as it was:
    /// something else added, changed or deleted it meanwhile. The first such path is in the error.
    pub fn check_applicable(&self, recorded: &Snapshot, current: &Snapshot) -> Result<(), Error> {
        let untouched = |path: &PathBuf| recorded.get(path) == current.get(path);
        match self
            .added
            .iter()
            .chain(&self.changed)
            .chain(&self.deleted)
            .find(|path| !untouched(path))
        {
            None => Ok(()),
            Some(path) => Err(Error::WorkspaceChanged { path: path.clone() }),
        }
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

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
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
        assert_eq!(set.changed, paths(&["a"]));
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
        assert!(set.check_applicable(&recorded, &recorded.clone()).is_ok());
    }

    #[test]
    fn a_changeset_is_refused_when_a_path_it_touches_changed_meanwhile() {
        let recorded = snapshot(&[("edit", at(1)), ("gone", at(1))]);
        let set = Changeset {
            added: paths(&["new"]),
            changed: paths(&["edit"]),
            deleted: paths(&["gone"]),
        };
        let refused = |current: Snapshot| match set.check_applicable(&recorded, &current) {
            Err(Error::WorkspaceChanged { path }) => path,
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
        assert!(set.check_applicable(&recorded, &current).is_ok());
    }
}

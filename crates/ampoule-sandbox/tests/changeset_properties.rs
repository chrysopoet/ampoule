//! Property tests of the changeset (ADR 0010, ADR 0045). The seed and the number of cases are
//! fixed, so every run checks the same inputs.
//!
//! Over generated pairs of snapshots, files, links and directories mixed: a changeset lists each
//! path at most once, in the list its presence says; a directory is listed only when it appears,
//! disappears or changes kind; and putting the changeset's entries over the first snapshot gives the
//! second, but for the change times of directories, which are not compared.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ampoule_sandbox::{Change, Changeset, Entry, Kind, Snapshot, Stamp};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn config() -> Config {
    Config {
        cases: 2048,
        rng_seed: RngSeed::Fixed(0x6368_616e_6765),
        failure_persistence: None,
        ..Config::default()
    }
}

/// A few paths that nest, so directories and what is inside them meet.
const PATHS: [&str; 8] = ["a", "a/b", "a/b/c", "a/d", "e", "e/f", "g", "a b"];

fn entry() -> impl Strategy<Value = Entry> {
    (
        prop_oneof![Just(Kind::File), Just(Kind::Symlink), Just(Kind::Directory)],
        0i64..3,
    )
        .prop_map(|(kind, seconds)| Entry {
            kind,
            changed: Stamp {
                seconds,
                nanoseconds: 0,
            },
        })
}

fn snapshot() -> impl Strategy<Value = BTreeMap<PathBuf, Entry>> {
    proptest::collection::vec(proptest::option::of(entry()), PATHS.len()).prop_map(|entries| {
        PATHS
            .iter()
            .zip(entries)
            .filter_map(|(path, entry)| entry.map(|entry| (PathBuf::from(path), entry)))
            .collect()
    })
}

fn of(map: &BTreeMap<PathBuf, Entry>) -> Snapshot {
    let mut snapshot = Snapshot::new();
    for (path, entry) in map {
        snapshot.insert(path.clone(), *entry);
    }
    snapshot
}

fn sorted(list: &[Change]) -> bool {
    list.windows(2).all(|pair| pair[0].path < pair[1].path)
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_changeset_says_what_happened_to_each_path(before in snapshot(), after in snapshot()) {
        let set = Changeset::between(&of(&before), &of(&after));
        prop_assert!(sorted(&set.added) && sorted(&set.changed) && sorted(&set.deleted));
        for path in PATHS.iter().map(PathBuf::from) {
            let listed: Vec<&Change> = set
                .added
                .iter()
                .chain(&set.changed)
                .chain(&set.deleted)
                .filter(|change| change.path == path)
                .collect();
            prop_assert!(listed.len() <= 1, "{path:?} listed twice");
            match (before.get(&path), after.get(&path)) {
                (None, None) => prop_assert!(listed.is_empty()),
                (None, Some(now)) => {
                    prop_assert_eq!(set.added.iter().find(|c| c.path == path).map(|c| c.kind), Some(now.kind))
                }
                (Some(was), None) => {
                    prop_assert_eq!(set.deleted.iter().find(|c| c.path == path).map(|c| c.kind), Some(was.kind))
                }
                (Some(was), Some(now)) => {
                    let changed = set.changed.iter().find(|c| c.path == path);
                    if was.kind == Kind::Directory && now.kind == Kind::Directory {
                        prop_assert!(changed.is_none(), "a directory listed as changed");
                    } else if was == now {
                        prop_assert!(changed.is_none());
                    } else {
                        prop_assert_eq!(changed.map(|c| c.kind), Some(now.kind));
                    }
                }
            }
        }
    }

    #[test]
    fn the_changeset_over_the_first_snapshot_gives_the_second(before in snapshot(), after in snapshot()) {
        let set = Changeset::between(&of(&before), &of(&after));
        let mut model = before.clone();
        for change in &set.deleted {
            model.remove(&change.path);
        }
        for change in set.added.iter().chain(&set.changed) {
            model.insert(change.path.clone(), after[&change.path]);
        }
        let without_directory_times = |map: &BTreeMap<PathBuf, Entry>| -> BTreeMap<PathBuf, (Kind, Option<Stamp>)> {
            map.iter()
                .map(|(path, entry)| {
                    let stamp = (entry.kind != Kind::Directory).then_some(entry.changed);
                    (path.clone(), (entry.kind, stamp))
                })
                .collect()
        };
        prop_assert_eq!(without_directory_times(&model), without_directory_times(&after));
    }

    #[test]
    fn nothing_changes_between_a_snapshot_and_itself(before in snapshot()) {
        prop_assert!(Changeset::between(&of(&before), &of(&before)).is_empty());
    }
}

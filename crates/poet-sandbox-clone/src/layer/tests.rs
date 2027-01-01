#[cfg(all(test, target_os = "macos"))]
mod suite {
    use std::fs;
    use std::path::{Path, PathBuf};

    use poet_sandbox::{
        Change, Changeset, Cloner, Conflicts, Error, IgnoreFile, KeptCopies, KeptId, Kind,
        LAYER_UPPER, LAYER_WORK,
    };
    use poet_sandbox_upper::host_permissions;
    use serde_json::{json, Value as Json};
    use tempfile::TempDir;

    use crate::sys;

    use super::super::diff::lstat;
    use super::super::state::{set_permissions, take_lease};
    use super::super::{LayerCloner, LayerKept, STATE};

    struct Scratch {
        _dir: TempDir,
        source: PathBuf,
        base: PathBuf,
        kept: PathBuf,
    }

    fn scratch() -> Scratch {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("project");
        put(&source, "src/main.rs", "fn main() {}\n");
        put(&source, "README.md", "readme\n");
        put(&source, "old.txt", "old\n");
        put(&source, "gone/a.txt", "a\n");
        put(&source, "gone/deep/b.txt", "b\n");
        put(&source, "redo/x.txt", "x\n");
        put(&source, "redo/y.txt", "y\n");
        Scratch {
            source,
            base: dir.path().join("layers"),
            kept: dir.path().join("kept"),
            _dir: dir,
        }
    }

    fn put(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Writes a file into the upper folder as the guest's kernel does through the server.
    fn guest_file(upper: &Path, path: &str, text: &str, mode: u32) {
        put(upper, path, text);
        set_permissions(&upper.join(path), 0o600).unwrap();
        mark(&upper.join(path), mode);
    }

    fn guest_dir(upper: &Path, path: &str, opaque: bool) {
        fs::create_dir_all(upper.join(path)).unwrap();
        mark(&upper.join(path), 0o040_755);
        if opaque {
            poet_sandbox_upper::set_opaque(&upper.join(path)).unwrap();
        }
    }

    fn whiteout(upper: &Path, path: &str) {
        put(upper, path, "");
        poet_sandbox_upper::write_whiteout(&upper.join(path)).unwrap();
    }

    fn mark(path: &Path, mode: u32) {
        poet_sandbox_upper::set_override(path, mode).unwrap();
    }

    fn names(list: &[Change]) -> Vec<String> {
        list.iter()
            .map(|change| poet_sandbox::relative_text(&change.path))
            .collect()
    }

    /// A command's work, as the overlay leaves it in the upper folder.
    fn work(upper: &Path) {
        guest_file(upper, "src/main.rs", "fn main() { run() }\n", 0o100_644);
        guest_file(upper, "README.md", "readme\n", 0o100_644);
        guest_file(upper, "new/n.txt", "n\n", 0o100_755);
        guest_dir(upper, "new", false);
        whiteout(upper, "old.txt");
        whiteout(upper, "gone");
        guest_dir(upper, "redo", true);
        guest_file(upper, "redo/x.txt", "x2\n", 0o100_644);
    }

    #[test]
    fn a_layer_is_made_without_reading_the_project_and_lists_nothing() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        let layer = workspace.layer().unwrap();
        assert_eq!(layer.lower, s.source);
        assert!(layer.dir.join(LAYER_UPPER).is_dir() && layer.dir.join(LAYER_WORK).is_dir());
        assert_eq!(workspace.root(), layer.dir.join(LAYER_UPPER));
        assert!(workspace.list().unwrap().changeset.is_empty());
    }

    #[test]
    fn the_changes_are_read_from_the_upper_folder_with_the_right_kinds() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.added), ["new", "new/n.txt"]);
        assert_eq!(
            names(&set.changed),
            ["redo/x.txt", "src/main.rs"],
            "README.md was copied up unchanged"
        );
        assert_eq!(
            names(&set.deleted),
            [
                "gone",
                "gone/a.txt",
                "gone/deep",
                "gone/deep/b.txt",
                "old.txt",
                "redo/y.txt"
            ]
        );
        assert_eq!(set.deleted[0].kind, Kind::Directory);
        assert_eq!(set.added[0].kind, Kind::Directory);
    }

    /// A folder the guest made where the project has a file is one change, and what the guest put
    /// in it is added, though the project's path to it runs through a file.
    #[test]
    fn a_folder_made_where_the_project_has_a_file_lists_what_it_holds_as_added() {
        let s = scratch();
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_dir(workspace.root(), "old.txt", true);
        guest_file(workspace.root(), "old.txt/in.txt", "in\n", 0o100_644);
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.changed), ["old.txt"]);
        assert_eq!(set.changed[0].kind, Kind::Directory);
        assert_eq!(names(&set.added), ["old.txt/in.txt"]);
    }

    /// A folder the guest replaced by a file lists what it held as deleted, and an apply does not
    /// remove the folder while it holds a file the project added in it meanwhile.
    #[test]
    fn a_folder_replaced_by_a_file_deletes_only_what_the_copy_saw() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "redo", "now a file\n", 0o100_644);
        let set = workspace.list().unwrap().changeset;
        assert_eq!(names(&set.changed), ["redo"]);
        assert_eq!(names(&set.deleted), ["redo/x.txt", "redo/y.txt"]);
        put(&s.source, "redo/mine.txt", "mine\n");
        let pending = workspace.list().unwrap();
        assert_eq!(
            names(&pending.changeset.deleted),
            ["redo/x.txt", "redo/y.txt"]
        );
        let applied = workspace.apply(&pending).unwrap();
        let refused: Vec<String> = applied
            .refused
            .iter()
            .map(|refusal| poet_sandbox::relative_text(&refusal.path))
            .collect();
        assert_eq!(refused, ["redo"]);
        assert_eq!(
            fs::read_to_string(s.source.join("redo/mine.txt")).unwrap(),
            "mine\n"
        );
    }

    #[test]
    fn an_apply_writes_exactly_the_changes_with_the_guests_modes_and_leaves_nothing_listed() {
        use std::os::unix::fs::PermissionsExt;
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        let applied = workspace.apply(&pending).unwrap();
        assert!(applied.refused.is_empty(), "{:?}", applied.refused);
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "fn main() { run() }\n"
        );
        assert_eq!(
            fs::read_to_string(s.source.join("redo/x.txt")).unwrap(),
            "x2\n"
        );
        let mode = fs::metadata(s.source.join("new/n.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        for gone in ["old.txt", "gone", "redo/y.txt"] {
            assert!(!s.source.join(gone).exists(), "{gone}");
        }
        assert!(workspace.list().unwrap().changeset.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn staging_restores_guest_modes_without_copying_overlay_attributes() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        for (name, mode) in [("private", 0o600), ("shared", 0o666), ("run", 0o751)] {
            guest_file(workspace.root(), name, "data", 0o100000 | mode);
        }
        let listed = workspace.list().unwrap();
        let result = workspace.apply(&listed).unwrap();
        assert!(result.refused.is_empty());
        assert_eq!(result.written, listed.changeset);
        for (name, mode) in [("private", 0o600), ("shared", 0o666), ("run", 0o751)] {
            let path = s.source.join(name);
            assert_eq!(host_permissions(&fs::metadata(&path).unwrap()), mode);
            assert_eq!(poet_sandbox_upper::override_mode(&path), None);
            assert_eq!(fs::read(path).unwrap(), b"data");
        }
    }

    #[test]
    fn a_path_the_project_changed_during_the_session_is_refused_and_the_others_are_written() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        put(&s.source, "src/main.rs", "the user's edit\n");
        let applied = workspace.apply(&pending).unwrap();
        assert_eq!(applied.refused.len(), 1);
        assert_eq!(
            applied.refused[0].error.code(),
            poet_sandbox::ErrorCode::WorkspaceChanged
        );
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "the user's edit\n"
        );
        assert!(s.source.join("new/n.txt").exists());
    }

    #[test]
    fn a_path_changed_in_the_layer_since_it_was_listed_is_refused_as_moved() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let pending = workspace.list().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        guest_file(workspace.root(), "src/main.rs", "newer\n", 0o100_644);
        let applied = workspace.apply(&pending).unwrap();
        let codes: Vec<_> = applied.refused.iter().map(|r| r.error.code()).collect();
        assert_eq!(codes, [poet_sandbox::ErrorCode::ChangeMoved]);
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "fn main() {}\n"
        );
    }

    #[test]
    fn dropping_seeds_removes_the_guests_writes_and_puts_back_nothing_of_the_callers_folder() {
        let s = scratch();
        // The caller's own build folder, hidden from the guest.
        put(&s.source, "target/secret.txt", "the caller's\n");
        let outside = s.base.parent().unwrap().join("outside");
        put(&outside, "cache/keep.txt", "outside\n");
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        let upper = workspace.root().to_path_buf();
        // The guest emptied the seed and wrote over it, as `cargo clean` and a build do.
        guest_dir(&upper, "target", true);
        guest_file(&upper, "target/debug/app", "built\n", 0o100_755);
        // A seed under folders made only to hold it.
        guest_dir(&upper, "made/for", false);
        guest_file(&upper, "made/for/cache/x", "x\n", 0o100_644);
        // A link the guest made where a seed's folder was: the seed is not followed out.
        std::os::unix::fs::symlink(&outside, upper.join("link")).unwrap();
        guest_file(&upper, "kept.txt", "a real change\n", 0o100_644);

        let seeds = ["target", "made/for/cache", "link/cache"].map(String::from);
        workspace.drop_seeds(&seeds).unwrap();

        assert!(lstat(&upper.join("target")).unwrap().is_none());
        assert!(lstat(&upper.join("made")).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(outside.join("cache/keep.txt")).unwrap(),
            "outside\n"
        );
        let set = workspace.list().unwrap().changeset;
        let all: Vec<String> = set.paths().map(|p| p.display().to_string()).collect();
        assert!(all.iter().all(|p| !p.starts_with("target")), "{all:?}");
        assert!(all.contains(&"kept.txt".to_string()), "{all:?}");
        assert_eq!(
            fs::read_to_string(s.source.join("target/secret.txt")).unwrap(),
            "the caller's\n"
        );
    }

    #[test]
    fn a_discard_puts_the_projects_version_back_and_a_bulk_discard_skips_a_conflict() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let one = Changeset {
            deleted: vec![
                Change::new("old.txt", Kind::File),
                Change::new("redo/y.txt", Kind::File),
            ],
            ..Changeset::default()
        };
        let discarded = workspace.discard(&one, Conflicts::Take).unwrap();
        assert_eq!(
            names(&discarded.discarded.deleted),
            ["old.txt", "redo/y.txt"]
        );
        let set = workspace.list().unwrap().changeset;
        assert!(!names(&set.deleted).contains(&"old.txt".to_string()));
        assert!(!names(&set.deleted).contains(&"redo/y.txt".to_string()));
        assert_eq!(
            fs::read_to_string(workspace.root().join("redo/y.txt")).unwrap(),
            "y\n"
        );

        put(&s.source, "src/main.rs", "the user's edit\n");
        let all = workspace.list().unwrap().changeset;
        let discarded = workspace.discard(&all, Conflicts::Skip).unwrap();
        assert_eq!(discarded.skipped, [PathBuf::from("src/main.rs")]);
        assert_eq!(
            names(&workspace.list().unwrap().changeset.changed),
            ["src/main.rs"]
        );
        assert_eq!(
            fs::read_to_string(s.source.join("src/main.rs")).unwrap(),
            "the user's edit\n"
        );
    }

    #[test]
    fn a_hold_and_a_session_on_a_kept_layer_refuse_each_other() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let reader = store.open(&id).unwrap();
        let hold = reader.hold().unwrap();
        let busy = store.open_for_session(&id).err().unwrap().code();
        assert_eq!(busy, poet_sandbox::ErrorCode::KeptCopyBusy);
        drop(hold);
        let session = store.open_for_session(&id).unwrap();
        let busy = reader.hold().err().unwrap().code();
        assert_eq!(busy, poet_sandbox::ErrorCode::KeptCopyBusy);
        drop(session);
        drop(reader.hold().unwrap());
    }

    #[test]
    fn a_new_child_after_review_stops_every_mutation() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        put(workspace.root(), "docs/first", "a");
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let pending = store.open(&id).unwrap().list().unwrap();
        let mut reviewed = store.open_reviewed(&id, pending.clone()).unwrap();
        put(reviewed.root(), "docs/second", "b");
        assert!(matches!(
            reviewed.apply(&pending),
            Err(Error::ChangeMoved { .. })
        ));
        assert!(matches!(
            reviewed.discard(&pending.changeset, Conflicts::Take),
            Err(Error::ChangeMoved { .. })
        ));
        // Model a descriptor duplicated while the lease was held. On Unix a
        // close alone can leave the lock held until the last duplicate closes.
        let lease = take_lease(&store.home(&id).unwrap()).unwrap().unwrap();
        let duplicate = lease.0.try_clone().unwrap();
        let busy = store.delete_reviewed(&id, &pending);
        assert!(matches!(busy, Err(Error::KeptCopyBusy { .. })), "{busy:?}");
        drop(lease);
        let stale = store.delete_reviewed(&id, &pending);
        assert!(matches!(stale, Err(Error::ChangeMoved { .. })), "{stale:?}");
        drop(duplicate);
        assert!(!s.source.join("docs").exists());
        assert!(reviewed.root().join("docs/first").is_file());
        assert!(reviewed.root().join("docs/second").is_file());
    }

    #[test]
    fn a_kept_layer_is_listed_opened_held_by_one_session_and_deleted() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        work(workspace.root());
        let id = workspace.keep().unwrap();
        drop(workspace);
        let store = LayerKept::new(&s.kept);
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].source, s.source);
        let held = store.open_for_session(&id).unwrap();
        assert_eq!(
            names(&held.list().unwrap().changeset.added),
            ["new", "new/n.txt"]
        );
        let busy = store.open_for_session(&id).err().unwrap().code();
        assert_eq!(busy, poet_sandbox::ErrorCode::KeptCopyBusy);
        let mut alone = store.open(&id).unwrap();
        let refused = alone
            .discard(&Changeset::default(), Conflicts::Take)
            .err()
            .unwrap()
            .code();
        assert_eq!(refused, poet_sandbox::ErrorCode::KeptCopyBusy);
        assert_eq!(
            store.delete(&id).err().unwrap().code(),
            poet_sandbox::ErrorCode::KeptCopyBusy
        );
        drop(held);
        store.delete(&id).unwrap();
        assert!(store.list().unwrap().is_empty());
    }

    /// Regression: listing read the state of every folder in the store, such as the 2 GB state of
    /// a disk copy, and each start of a world listed the store twice. A folder with no layer is
    /// not a kept layer, whatever its state holds, and is not read.
    #[test]
    fn a_folder_without_a_layer_is_not_a_kept_layer() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        let id = workspace.keep().unwrap();
        drop(workspace);
        let other = "0123456789abcdef0123456789abcdef";
        fs::create_dir_all(s.kept.join(other)).unwrap();
        fs::copy(
            s.kept.join(id.as_str()).join(STATE),
            s.kept.join(other).join(STATE),
        )
        .unwrap();
        let store = LayerKept::new(&s.kept);
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        let other = KeptId::parse(other).unwrap();
        assert_eq!(
            store.info(&other).err().unwrap().code(),
            poet_sandbox::ErrorCode::KeptCopyUnknown
        );
    }

    #[test]
    fn a_change_made_in_one_session_is_a_conflict_when_the_project_changes_it_before_the_next() {
        let s = scratch();
        let mut workspace = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "README.md", "agent\n", 0o100_644);
        let id = workspace.keep().unwrap();
        drop(workspace);
        std::thread::sleep(std::time::Duration::from_millis(20));
        put(&s.source, "README.md", "the user's edit between sessions\n");
        let store = LayerKept::new(&s.kept);
        let mut next = store.open_for_session(&id).unwrap();
        let pending = next.list().unwrap();
        let applied = next.apply(&pending).unwrap();
        assert_eq!(
            applied.refused.len(),
            1,
            "the edit came after the agent's change"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_replaced_ignore_file_cannot_redirect_the_snapshot_read() {
        let s = scratch();
        put(&s.source, ".gitignore", "first\n");
        let entries = crate::snapshot::ignore_entries(&s.source).unwrap();
        let path = s.source.join(".gitignore");
        fs::remove_file(&path).unwrap();
        put(&s.source, "other", "second\n");
        std::os::unix::fs::symlink("other", path).unwrap();
        assert!(crate::ignore_files(&s.source, &entries).is_err());
        assert!(crate::snapshot::ignore_entries(&s.source)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn older_kept_layers_cannot_hide_changes_under_new_host_rules() {
        let s = scratch();
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        let id = copy.keep().unwrap();
        drop(copy);
        let store = LayerKept::new(&s.kept);
        let path = store.home(&id).unwrap().join(STATE);
        let mut saved: Json = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        saved.as_object_mut().unwrap().remove("ignore_files");
        fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
        put(&s.source, ".gitignore", "*\n");
        assert!(store.open(&id).unwrap().ignore_files().unwrap().is_empty());
        saved["ignore_files"] = json!(false);
        fs::write(path, serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(store.open(&id).is_err());
    }

    #[test]
    fn a_kept_layer_uses_the_initial_ignore_files_even_after_reopening() {
        let s = scratch();
        put(&s.source, ".gitignore", "before\n");
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(copy.root(), "src/change", "x", 0o100_644);
        put(&s.source, ".gitignore", "between\n");
        let id = copy.keep().unwrap();
        drop(copy);
        put(&s.source, "src/.gitignore", "change\n");
        fs::remove_file(s.source.join(".gitignore")).unwrap();
        let reopened = LayerKept::new(&s.kept).open(&id).unwrap();
        assert_eq!(
            reopened.ignore_files().unwrap(),
            vec![IgnoreFile {
                dir: PathBuf::new(),
                text: "before\n".into(),
            }]
        );
    }

    #[test]
    fn the_ignore_files_are_those_above_a_change_read_from_the_project() {
        let s = scratch();
        put(&s.source, ".git/info/exclude", "*.tmp\n");
        put(&s.source, ".gitignore", "target/\n");
        put(&s.source, "src/.gitignore", "gen/\n");
        put(&s.source, "web/.gitignore", "dist/\n");
        let workspace = LayerCloner::new(&s.base)
            .clone_workspace(&s.source)
            .unwrap();
        guest_file(workspace.root(), "src/gen/a.rs", "", 0o100_644);
        guest_file(workspace.root(), ".gitignore", "*\n", 0o100_644);
        let files: Vec<(String, String)> = workspace
            .ignore_files()
            .unwrap()
            .into_iter()
            .map(|f| (f.dir.to_string_lossy().into_owned(), f.text))
            .collect();
        assert_eq!(
            files,
            [
                (String::new(), "*.tmp\n".to_string()),
                (String::new(), "target/\n".to_string()),
                ("src".to_string(), "gen/\n".to_string()),
            ]
        );
    }

    #[test]
    fn checkpoints_save_list_and_rewind_bash_writes() {
        let s = scratch();
        put(&s.source, "app.txt", "hello");
        put(&s.source, "keep.txt", "stay");
        let mut copy = LayerCloner::new(&s.base)
            .with_kept(&s.kept)
            .clone_workspace(&s.source)
            .unwrap();

        // Invalid checkpoint names are refused cleanly.
        for bad in ["", ".", "..", "../escape", "a/b", "with space"] {
            assert_eq!(
                copy.checkpoint(bad).unwrap_err().code(),
                poet_sandbox::ErrorCode::CheckpointInvalid
            );
            assert_eq!(
                copy.rewind(bad).unwrap_err().code(),
                poet_sandbox::ErrorCode::CheckpointInvalid
            );
        }
        assert_eq!(
            copy.rewind("missing").unwrap_err().code(),
            poet_sandbox::ErrorCode::CheckpointUnknown
        );

        // Save initial clean checkpoint, then simulate bash writes (modify same-size file, add
        // nested file and symlink, delete existing file via whiteout).
        let clean = copy.checkpoint("clean").unwrap();
        assert_eq!(clean.name, "clean");
        assert_eq!(clean.pending, 0);

        guest_file(copy.root(), "app.txt", "v1111", 0o100_644);
        guest_file(copy.root(), "nested/added.txt", "step1", 0o100_644);
        let step1 = copy.checkpoint("step1").unwrap();
        assert_eq!(step1.pending, 3); // nested/, nested/added.txt, app.txt

        // Further destructive bash writes after step1: same-size edit, extra file, whiteout delete.
        guest_file(copy.root(), "app.txt", "v2222", 0o100_644);
        guest_file(copy.root(), "trash.tmp", "boom", 0o100_644);
        #[cfg(unix)]
        {
            poet_sandbox_upper::write_whiteout(&copy.root().join("keep.txt")).unwrap();
            sys::symlink(Path::new("app.txt"), &copy.root().join("link.txt")).unwrap();
        }
        assert!(copy.changes().unwrap().len() >= 5);

        let listed = copy.checkpoints().unwrap();
        let names: Vec<&str> = listed.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["clean", "step1"]);

        // Rewind to step1: app.txt returns to "v1111", nested/added.txt remains, trash/whiteout/link gone.
        let rewound = copy.rewind("step1").unwrap();
        assert_eq!(rewound.name, "step1");
        assert_eq!(rewound.pending, 3);
        assert_eq!(
            fs::read_to_string(copy.root().join("app.txt")).unwrap(),
            "v1111"
        );
        assert_eq!(
            fs::read_to_string(copy.root().join("nested/added.txt")).unwrap(),
            "step1"
        );
        assert!(!copy.root().join("trash.tmp").exists());
        assert!(!copy.root().join("keep.txt").exists());
        assert!(!copy.root().join("link.txt").exists());
        assert!(copy.changes().unwrap().deleted.is_empty());

        // Keep the copy, reopen from store, and verify checkpoints survive persistence and can be
        // rewound repeatedly (to clean, then back to step1!).
        let id = copy.keep().unwrap();
        drop(copy);

        let store = LayerKept::new(&s.kept);
        let mut reopened = store.open(&id).unwrap();
        assert_eq!(reopened.checkpoints().unwrap().len(), 2);

        let rewound_clean = reopened.rewind("clean").unwrap();
        assert_eq!(rewound_clean.pending, 0);
        assert!(reopened.changes().unwrap().is_empty());

        let rewound_again = reopened.rewind("step1").unwrap();
        assert_eq!(rewound_again.pending, 3);
        assert_eq!(
            fs::read_to_string(reopened.root().join("app.txt")).unwrap(),
            "v1111"
        );

        // An active session lease blocks outside checkpoint/rewind with KeptCopyBusy.
        let _active = store.open_for_session(&id).unwrap();
        assert_eq!(
            reopened.checkpoint("blocked").unwrap_err().code(),
            poet_sandbox::ErrorCode::KeptCopyBusy
        );
        assert_eq!(
            reopened.rewind("clean").unwrap_err().code(),
            poet_sandbox::ErrorCode::KeptCopyBusy
        );
    }
}

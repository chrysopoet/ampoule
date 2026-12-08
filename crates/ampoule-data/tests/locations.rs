//! The locations of ampoule, on a home directory of the test's own.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ampoule_data::{DataError, Locations};

/// A home directory with a project folder under it, which is a workspace once initialised.
struct Home {
    _dir: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
}

fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(dir.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(project.join(".git")).unwrap();
    Home {
        _dir: dir,
        home,
        project,
    }
}

fn locations(home: &Home) -> Locations {
    Locations::at(home.home.clone(), home.home.clone())
}

fn create_workspace(home: &Home, dir: &Path) -> workroom::Workspace {
    let rooms = workroom::Workroom::new(
        workroom_fs::FsRegistry::for_home(&home.home),
        workroom_fs::FsDirectories,
        home.home.clone(),
    );
    rooms.create("anvil", dir, false).unwrap();
    rooms.locate(dir).unwrap()
}

#[test]
fn a_directory_with_no_workspace_is_refused_and_none_is_created() {
    let home = home();
    match locations(&home).workspace_of(&home.project) {
        Err(DataError::NoWorkspace { dir }) => assert_eq!(dir, home.project),
        other => panic!("{other:?}"),
    }
    assert!(!home
        .home
        .join(".chrysopoet")
        .join("workspaces")
        .join("anvil")
        .exists());
}

#[test]
fn a_directory_in_a_workspace_finds_it() {
    let home = home();
    create_workspace(&home, &home.project);
    let inside = home.project.join("src");
    fs::create_dir_all(&inside).unwrap();
    let workspace = locations(&home).workspace_of(&inside).unwrap();
    assert_eq!(workspace.name.as_str(), "anvil");
}

#[test]
fn the_copies_are_in_the_workspace_and_made_when_asked_for() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let copies = locations(&home).copies_dir(&workspace).unwrap();
    assert!(copies.is_dir());
    assert!(copies.ends_with("anvil/ampoule/copies") || copies.ends_with("anvil/ampoule/copies/"));
    assert!(copies.starts_with(home.home.join(".chrysopoet/workspaces")));
}

#[test]
fn the_disk_images_of_grants_are_in_the_workspace_for_the_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let disks = locations(&home).disks_dir(&workspace).unwrap();
    assert!(disks.is_dir());
    assert!(disks.ends_with("anvil/ampoule/disks"));
    assert_eq!(
        fs::metadata(&disks).unwrap().permissions().mode() & 0o077,
        0
    );
    // Asking again is not an error.
    assert_eq!(locations(&home).disks_dir(&workspace).unwrap(), disks);
}

#[test]
fn a_hold_keeps_the_workspace_from_being_deleted() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let rooms = workroom::Workroom::new(
        workroom_fs::FsRegistry::for_home(&home.home),
        workroom_fs::FsDirectories,
        home.home.clone(),
    );
    let hold = locations(&home).hold(&workspace).unwrap();
    assert!(
        rooms.delete("anvil").is_err(),
        "a held workspace was deleted"
    );
    drop(hold);
    rooms.delete("anvil").unwrap();
}

#[test]
fn a_secret_is_read_from_its_file_without_its_trailing_newline() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let locations = locations(&home);
    assert_eq!(locations.read_secret(&workspace, "TOKEN").unwrap(), None);
    let path = locations.secret_file(&workspace, "TOKEN").unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "value\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        locations.read_secret(&workspace, "TOKEN").unwrap(),
        Some(b"value".to_vec())
    );
}

#[test]
fn a_secret_that_others_can_read_is_refused() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let locations = locations(&home);
    let path = locations.secret_file(&workspace, "TOKEN").unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "value").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        locations.read_secret(&workspace, "TOKEN"),
        Err(DataError::SecretNotPrivate { .. })
    ));
}

#[test]
fn the_image_is_in_the_products_own_folder_not_in_a_workspace() {
    let home = home();
    let digest = "a".repeat(64);
    let dir = locations(&home).image_dir(&digest).unwrap();
    assert_eq!(
        dir,
        home.home
            .join(".chrysopoet/ampoule/images")
            .join(&digest)
            .join("rootfs")
    );
    assert!(locations(&home).image_dir("A".repeat(64).as_str()).is_err());
    assert!(locations(&home).image_dir("abc").is_err());
}

#[test]
fn the_runner_is_the_one_beside_the_binary() {
    assert_eq!(
        ampoule_data::runner_beside(Path::new("/opt/bin/ampoule")),
        PathBuf::from("/opt/bin/ampoule-krun-runner")
    );
}

// A workspace made on first use, through workroom (ADR 0020).

#[test]
fn a_first_use_makes_the_proposed_workspace_once() {
    let home = home();
    let src = home.project.join("src");
    fs::create_dir_all(&src).unwrap();
    let locations = locations(&home);
    let (made, created) = locations.locate_or_create_workspace(&src).unwrap();
    assert!(created);
    assert_eq!(
        made.dir, home.project,
        "the repository root, as workroom proposes"
    );
    assert_eq!(made.name.as_str(), "project");
    let (again, created) = locations.locate_or_create_workspace(&src).unwrap();
    assert!(!created);
    assert_eq!(again, made);
}

#[test]
fn asking_creates_what_the_user_chose() {
    let home = home();
    let src = home.project.join("src");
    fs::create_dir_all(&src).unwrap();
    let mut out = Vec::new();
    let made = locations(&home)
        .create_workspace_asking(&src, &mut std::io::Cursor::new(".\nmine\n"), &mut out)
        .unwrap();
    assert_eq!(made.dir, src);
    assert_eq!(made.name.as_str(), "mine");
    let prompt = String::from_utf8(out).unwrap();
    assert!(prompt.contains("Main directory ["), "{prompt}");
    assert_eq!(locations(&home).workspace_of(&src).unwrap(), made);
}

#[test]
fn the_home_directory_is_never_made_a_workspace() {
    let home = home();
    assert!(matches!(
        locations(&home).locate_or_create_workspace(&home.home),
        Err(DataError::Workroom(workroom::Error::RefusedDirectory(_)))
    ));
}

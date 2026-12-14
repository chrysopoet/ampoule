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
fn a_deleted_workspace_is_gone_with_its_data_and_its_folder_stays() {
    let home = home();
    let locations = locations(&home);
    let (workspace, _) = locations.locate_or_create_workspace(&home.project).unwrap();
    let data = locations.copies_dir(&workspace).unwrap();
    let hold = locations.hold(&workspace).unwrap();
    assert!(
        locations.delete_workspace(&workspace).is_err(),
        "a held workspace was deleted"
    );
    drop(hold);
    locations.delete_workspace(&workspace).unwrap();
    assert!(matches!(
        locations.workspace_of(&home.project),
        Err(DataError::NoWorkspace { .. })
    ));
    assert!(!data.exists(), "the workspace's data stayed");
    assert!(home.project.is_dir(), "the main directory was touched");
}

fn rooms(home: &Home) -> workroom::Workroom<workroom_fs::FsRegistry, workroom_fs::FsDirectories> {
    workroom::Workroom::new(
        workroom_fs::FsRegistry::for_home(&home.home),
        workroom_fs::FsDirectories,
        home.home.clone(),
    )
}

/// The id at the start of an account, before its first `/`.
fn id_of(account: &str) -> &str {
    account.split('/').next().unwrap()
}

#[test]
fn a_secrets_account_is_stable_and_names_the_secret() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let locations = locations(&home);
    let account = locations.secret_account(&workspace, "TOKEN").unwrap();
    assert!(account.ends_with("/secret/TOKEN"), "{account}");
    assert_eq!(id_of(&account).len(), 32);
    assert_eq!(
        locations.secret_account(&workspace, "TOKEN").unwrap(),
        account
    );
    assert_ne!(
        locations.secret_account(&workspace, "OTHER").unwrap(),
        account
    );
}

#[test]
fn a_renamed_workspace_keeps_its_secrets_and_a_new_one_of_the_old_name_has_none() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let locations = locations(&home);
    let before = locations.secret_account(&workspace, "TOKEN").unwrap();
    rooms(&home).rename("anvil", "forge").unwrap();
    let renamed = locations.workspace_of(&home.project).unwrap();
    assert_eq!(renamed.name.as_str(), "forge");
    assert_eq!(locations.secret_account(&renamed, "TOKEN").unwrap(), before);

    let other = home.home.join("other");
    fs::create_dir_all(other.join(".git")).unwrap();
    rooms(&home).create("anvil", &other, false).unwrap();
    let reused = locations.workspace_of(&other).unwrap();
    assert_eq!(reused.name.as_str(), "anvil");
    assert_ne!(
        id_of(&locations.secret_account(&reused, "TOKEN").unwrap()),
        id_of(&before)
    );
}

#[test]
fn the_receipt_keys_account_is_the_users_not_a_workspaces() {
    let home = home();
    let workspace = create_workspace(&home, &home.project);
    let locations = locations(&home);
    let account = locations.receipt_key_account().unwrap();
    assert!(account.ends_with("/receipt-key"), "{account}");
    assert_eq!(locations.receipt_key_account().unwrap(), account);
    assert_ne!(
        id_of(&locations.secret_account(&workspace, "TOKEN").unwrap()),
        id_of(&account)
    );
    // Another home has another id, so its items are never this home's.
    let elsewhere = self::home();
    assert_ne!(
        Locations::at(elsewhere.home.clone(), elsewhere.home.clone())
            .receipt_key_account()
            .unwrap(),
        account
    );
    let folder = home.home.join(".chrysopoet/ampoule");
    assert_eq!(
        fs::metadata(&folder).unwrap().permissions().mode() & 0o077,
        0
    );
}

#[test]
fn an_id_ampoule_did_not_write_is_refused() {
    let home = home();
    let locations = locations(&home);
    let file = home.home.join(".chrysopoet/ampoule/store-id");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "../other\n").unwrap();
    match locations.receipt_key_account() {
        Err(error @ DataError::BadStoreId(_)) => assert_eq!(error.code(), "data"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn processes_that_make_the_id_at_once_agree_on_one() {
    let home = home();
    let homes: Vec<PathBuf> = (0..8).map(|_| home.home.clone()).collect();
    let accounts: Vec<String> = homes
        .into_iter()
        .map(|dir| {
            std::thread::spawn(move || {
                Locations::at(dir.clone(), dir)
                    .receipt_key_account()
                    .unwrap()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    assert!(
        accounts.windows(2).all(|pair| pair[0] == pair[1]),
        "{accounts:?}"
    );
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
    assert_eq!(
        ampoule_data::belljar_runner_beside(Path::new("/opt/bin/ampoule")),
        PathBuf::from("/opt/bin/ampoule-belljar-runner")
    );
}

// A workspace made on first use, through workroom.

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

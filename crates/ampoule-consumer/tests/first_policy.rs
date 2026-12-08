//! Another product offers its user a workspace's first policy (ADR 0051), with ampoule's library
//! alone: what it would name, then the file written and locked, and never written twice.

use std::fs;

#[test]
fn a_first_policy_is_proposed_written_with_its_lock_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("go.mod"), "module x\n").unwrap();
    let proposed = ampoule_vm::propose_policy(&project).unwrap();
    let catalog = ampoule_toolchain::Catalog::builtin().unwrap();
    let has_go = catalog
        .packs()
        .iter()
        .any(|p| p.tool == "go" && p.arch == std::env::consts::ARCH);
    assert_eq!(
        proposed.iter().any(|d| d.tool == "go"),
        has_go,
        "{proposed:?}"
    );

    let path = dir.path().join("ampoule").join("policy.toml");
    let written = ampoule_vm::init_policy(&path, &project).unwrap();
    assert_eq!(written, proposed);
    let policy = ampoule_policy::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    let named: Vec<String> = written.iter().map(|d| d.reference()).collect();
    assert_eq!(policy.toolchains, named);
    if !written.is_empty() {
        assert!(ampoule_toolchain::lock_path(&path).is_file());
    }

    fs::write(&path, "# the user's own\n").unwrap();
    let again = ampoule_vm::init_policy(&path, &project).unwrap_err();
    assert_eq!(again.code(), "policy_exists");
    assert_eq!(fs::read_to_string(&path).unwrap(), "# the user's own\n");
}

#![cfg(unix)]
//! Another product offers its user a workspace's first policy, with poet-sandbox's
//! library alone: what it would name and the hosts it would propose, then the file written with no
//! host allowed and no lock yet (each pack is locked the first time a run needs it), and never
//! written twice.

use std::fs;

#[test]
fn a_first_policy_is_proposed_written_without_a_lock_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("go.mod"), "module x\n").unwrap();
    let proposed = poet_sandbox_vm::propose_policy(&project).unwrap();
    let named: Vec<String> = proposed.toolchains.iter().map(|d| d.reference()).collect();
    assert_eq!(named, ["go@1.27.4"], "{proposed:?}");

    let path = dir.path().join("poet-sandbox").join("policy.toml");
    let hosts: Vec<&str> = proposed.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(hosts, ["proxy.golang.org", "sum.golang.org"]);

    let written = poet_sandbox_vm::init_policy(&path, &project).unwrap();
    assert_eq!(written, proposed);
    let policy = poet_sandbox_policy::parse(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(policy.toolchains, named);
    assert!(policy.network.hosts().is_empty(), "proposed, never allowed");
    assert!(
        !poet_sandbox_packs::lock_path(&path).exists(),
        "nothing is installed or locked before a run needs it"
    );

    fs::write(&path, "# the user's own\n").unwrap();
    let again = poet_sandbox_vm::init_policy(&path, &project).unwrap_err();
    assert_eq!(again.code(), "policy_exists");
    assert_eq!(fs::read_to_string(&path).unwrap(), "# the user's own\n");
}

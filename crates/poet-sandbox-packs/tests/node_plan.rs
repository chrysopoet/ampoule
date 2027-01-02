//! The Node installer's plan: an exact version, two architectures, the one host, and the version
//! passed as an argument and never spliced into the script (ADR c3wr).

use poet_sandbox_packs::core::{Installer, Kind, PlanError};
use poet_sandbox_packs::node::{NodeInstaller, HOST, SCRIPT};

#[test]
fn the_installer_passes_the_contract() {
    poet_sandbox_packs::testkit::installer_contract(&NodeInstaller, "26.14.0");
}

#[test]
fn an_exact_version_gives_the_plan_for_the_one_host() {
    for arch in ["aarch64", "x86_64"] {
        let plan = NodeInstaller.plan("26.14.0", arch).expect("plans");
        assert_eq!(plan.kind, Kind::Node);
        assert_eq!(plan.version, "26.14.0");
        assert_eq!(plan.arch, arch);
        assert_eq!(plan.hosts, vec![HOST.to_string()]);
        assert_eq!(HOST, "nodejs.org");
        assert_eq!(
            plan.program,
            ["sh", "-c", SCRIPT, "poet-packs-node", "26.14.0"]
        );
    }
}

#[test]
fn a_leading_v_is_read_as_the_same_version() {
    assert_eq!(
        NodeInstaller.plan("v26.14.0", "x86_64").unwrap().version,
        "26.14.0"
    );
}

#[test]
fn a_range_an_alias_or_an_injected_string_is_no_version() {
    for text in [
        "lts/*",
        "26",
        "26.14",
        ">=20",
        "^26.14.0",
        "26.14.0; rm -rf /",
        "node",
        "",
    ] {
        assert_eq!(
            NodeInstaller.plan(text, "aarch64"),
            Err(PlanError::BadVersion),
            "{text:?}"
        );
    }
}

#[test]
fn an_architecture_with_no_build_is_refused() {
    assert_eq!(
        NodeInstaller.plan("26.14.0", "riscv64"),
        Err(PlanError::UnsupportedArch)
    );
}

#[test]
fn the_script_never_takes_the_version_from_its_own_text() {
    assert!(!SCRIPT.contains("26."));
    assert!(SCRIPT.contains("v=\"$1\""));
    assert!(SCRIPT.contains("https://nodejs.org/dist/"));
}

/// ADR c3wr: the archive has no names that differ only in case, so any folder holds the pack.
#[test]
fn a_node_pack_needs_no_folder_that_tells_case_apart() {
    assert!(!NodeInstaller.needs_case());
}

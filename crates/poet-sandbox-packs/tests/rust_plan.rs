//! The Rust installer's plan: an exact version, two architectures, the one host, and the version
//! passed as an argument and never spliced into the script (ADR f4mr, decision 2).

use poet_sandbox_packs::core::{Installer, Kind, PlanError};
use poet_sandbox_packs::rust::{RustInstaller, HOST, SCRIPT};

#[test]
fn the_installer_passes_the_contract() {
    poet_sandbox_packs::testkit::installer_contract(&RustInstaller, "1.100.1");
}

#[test]
fn an_exact_version_gives_a_plan_for_the_rust_distribution_alone() {
    let plan = RustInstaller.plan("1.100.1", "aarch64").expect("plans");
    assert_eq!(plan.kind, Kind::Rust);
    assert_eq!(plan.version, "1.100.1");
    assert_eq!(plan.hosts, vec![HOST.to_string()]);
    assert_eq!(plan.program[0], "sh");
    assert_eq!(plan.program[1], "-c");
    assert_eq!(plan.program[3], "poet-packs-rust");
    assert_eq!(plan.program[4], "1.100.1");
}

#[test]
fn a_leading_v_is_read_as_the_same_version() {
    assert_eq!(
        RustInstaller.plan("v1.100.1", "x86_64").unwrap().version,
        "1.100.1"
    );
}

#[test]
fn a_range_or_a_channel_is_no_version() {
    for text in ["stable", "1.100", "^1.100.1", "1.100.1; rm -rf /", ""] {
        assert_eq!(
            RustInstaller.plan(text, "aarch64"),
            Err(PlanError::BadVersion),
            "{text:?}"
        );
    }
}

#[test]
fn an_architecture_with_no_build_is_refused() {
    assert_eq!(
        RustInstaller.plan("1.100.1", "riscv64"),
        Err(PlanError::UnsupportedArch)
    );
}

#[test]
fn the_script_never_takes_the_version_from_its_own_text() {
    assert!(!SCRIPT.contains("1.100"));
    assert!(SCRIPT.contains("\"$v\""));
}

/// ADR n5rb: a Rust toolchain has no names that differ only in case, so any folder holds it.
#[test]
fn a_rust_pack_needs_no_folder_that_tells_case_apart() {
    assert!(!RustInstaller.needs_case());
}

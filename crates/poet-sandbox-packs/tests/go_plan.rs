//! The Go installer's plan: an exact version, two architectures, the one host, and the version
//! passed as an argument and never spliced into the script (ADR 7f78).

use poet_sandbox_packs::core::{Installer, Kind, PlanError};
use poet_sandbox_packs::go::{GoInstaller, HOST, SCRIPT};

#[test]
fn the_installer_passes_the_contract() {
    poet_sandbox_packs::testkit::installer_contract(&GoInstaller, "1.27.4");
}

#[test]
fn an_exact_version_gives_the_plan_for_the_one_host() {
    for arch in ["aarch64", "x86_64"] {
        let plan = GoInstaller.plan("1.27.4", arch).expect("plans");
        assert_eq!(plan.kind, Kind::Go);
        assert_eq!(plan.version, "1.27.4");
        assert_eq!(plan.arch, arch);
        assert_eq!(plan.hosts, vec![HOST.to_string()]);
        assert_eq!(HOST, "dl.google.com");
        assert_eq!(
            plan.program,
            ["sh", "-c", SCRIPT, "poet-packs-go", "1.27.4"]
        );
    }
}

#[test]
fn a_minor_a_prerelease_or_an_injected_string_is_no_version() {
    for text in [
        "1.27",
        "go1.27.4",
        "1.28rc1",
        "1.27.4; rm -rf /",
        "local",
        "",
    ] {
        assert_eq!(
            GoInstaller.plan(text, "aarch64"),
            Err(PlanError::BadVersion),
            "{text:?}"
        );
    }
}

#[test]
fn an_architecture_with_no_build_is_refused() {
    assert_eq!(
        GoInstaller.plan("1.27.4", "riscv64"),
        Err(PlanError::UnsupportedArch)
    );
}

#[test]
fn the_script_never_takes_the_version_from_its_own_text() {
    assert!(!SCRIPT.contains("1.27"));
    assert!(SCRIPT.contains("v=\"$1\""));
    assert!(SCRIPT.contains("https://dl.google.com/go"));
}

/// ADR 7f78: the archive has no names that differ only in case, so any folder holds the pack.
#[test]
fn a_go_pack_needs_no_folder_that_tells_case_apart() {
    assert!(!GoInstaller.needs_case());
}

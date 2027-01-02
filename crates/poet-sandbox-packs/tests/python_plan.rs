//! The Python installer's plan: an exact version, two architectures, GitHub's two hosts, and the
//! version passed as an argument and never spliced into the script (ADR w5p3).

use poet_sandbox_packs::core::{Installer, Kind, PlanError};
use poet_sandbox_packs::python::{PythonInstaller, HOSTS, SCRIPT};

#[test]
fn the_installer_passes_the_contract() {
    poet_sandbox_packs::testkit::installer_contract(&PythonInstaller, "3.13.18");
}

#[test]
fn an_exact_version_gives_the_plan_for_githubs_hosts() {
    for arch in ["aarch64", "x86_64"] {
        let plan = PythonInstaller.plan("3.13.18", arch).expect("plans");
        assert_eq!(plan.kind, Kind::Python);
        assert_eq!(plan.version, "3.13.18");
        assert_eq!(plan.arch, arch);
        assert_eq!(
            plan.hosts,
            ["github.com", "release-assets.githubusercontent.com"]
        );
        assert_eq!(plan.hosts, HOSTS);
        assert_eq!(
            plan.program,
            ["sh", "-c", SCRIPT, "poet-packs-python", "3.13.18"]
        );
    }
}

#[test]
fn a_range_a_minor_a_prerelease_or_an_injected_string_is_no_version() {
    for text in [
        "3.13",
        ">=3.11",
        "3.16.0a2",
        "3.13.18t",
        "cpython-3.13.18",
        "3.13.18; rm -rf /",
        "system",
        "",
    ] {
        assert_eq!(
            PythonInstaller.plan(text, "aarch64"),
            Err(PlanError::BadVersion),
            "{text:?}"
        );
    }
}

#[test]
fn an_architecture_with_no_build_is_refused() {
    assert_eq!(
        PythonInstaller.plan("3.13.18", "riscv64"),
        Err(PlanError::UnsupportedArch)
    );
}

#[test]
fn the_script_never_takes_the_version_from_its_own_text() {
    assert!(!SCRIPT.contains("3.13"));
    assert!(SCRIPT.contains("v=\"$1\""));
    assert!(SCRIPT.contains("https://github.com/astral-sh/python-build-standalone"));
}

/// ADR w5p3: the build's terminfo holds names that differ only in case.
#[test]
fn a_python_pack_needs_a_folder_that_tells_case_apart() {
    assert!(PythonInstaller.needs_case());
}

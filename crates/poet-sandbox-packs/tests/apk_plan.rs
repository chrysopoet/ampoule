//! The userland's plan: the installer contract, the one pinned version, the pinned packages and
//! boot files passed as arguments, and nothing pinned spliced into the script (ADR n5rb).

use poet_sandbox_packs::apk as potion_apk;
use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::testkit as potion_testkit;
use potion::{Installer, Kind, PlanError};
use potion_apk::{
    ApkInstaller, Package, ASKED, BOOT, HELD, HOST, KEY_SHA256, PACKAGES, REPOSITORY, SCRIPT,
    VERSION,
};

#[test]
fn the_installer_passes_the_contract() {
    potion_testkit::installer_contract(&ApkInstaller, VERSION);
}

#[test]
fn another_exact_version_is_a_set_it_does_not_pin() {
    assert_eq!(
        ApkInstaller.plan("2026.1.1", "aarch64"),
        Err(PlanError::UnknownVersion)
    );
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[test]
fn the_plan_passes_each_boot_file_and_package_with_its_sha256_in_order() {
    for arch in ["aarch64", "x86_64"] {
        let plan = ApkInstaller.plan(VERSION, arch).expect("plans");
        assert_eq!(plan.kind, Kind::Userland);
        assert_eq!(plan.hosts, vec![HOST.to_string()]);
        assert_eq!(
            plan.program[..5],
            ["sh", "-c", SCRIPT, "poet-packs-apk", HELD]
        );
        let pinned = |list: &[Package]| -> Vec<String> {
            list.iter()
                .flat_map(|p| {
                    [
                        format!("{}={}", p.name, p.version),
                        p.sha256(arch).unwrap().to_string(),
                    ]
                })
                .collect()
        };
        let boot = pinned(BOOT);
        assert_eq!(plan.program[5..5 + boot.len()], boot[..]);
        assert_eq!(plan.program[5 + boot.len()], "--");
        assert_eq!(plan.program[6 + boot.len()..], pinned(PACKAGES)[..]);
    }
}

#[test]
fn the_set_holds_a_shell_coreutils_git_and_a_linker_once_each_sorted() {
    let names: Vec<&str> = PACKAGES.iter().map(|p| p.name).collect();
    // gcc, binutils (ld) and the C library's headers and start files: a Rust toolchain links with them (ADR n5rb).
    for wanted in [
        "bash",
        "dash-binsh",
        "coreutils",
        "git",
        "gcc",
        "binutils",
        "glibc-2.44-dev",
    ] {
        assert!(names.contains(&wanted), "{wanted} is in the set");
    }
    let pairs: Vec<String> = PACKAGES
        .iter()
        .map(|p| format!("{}={}", p.name, p.version))
        .collect();
    let mut sorted = pairs.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(pairs, sorted, "sorted, with no package twice");
    for p in PACKAGES {
        assert!(p.version.contains("-r"), "{} has an apk version", p.name);
    }
}

#[test]
fn every_pin_is_a_sha256_and_apk_is_the_first_boot_file() {
    assert!(is_sha256(KEY_SHA256));
    assert_eq!(BOOT[0].name, "apk-tools");
    for p in BOOT.iter().chain(PACKAGES) {
        assert!(is_sha256(p.aarch64) && is_sha256(p.x86_64), "{}", p.name);
        assert_ne!(p.aarch64, p.x86_64, "{} differs by architecture", p.name);
    }
    assert_eq!(Package::sha256(&BOOT[0], "riscv64"), None);
}

#[test]
fn the_asked_packages_are_in_the_set() {
    assert_eq!(
        ASKED,
        [
            "bash",
            "dash-binsh",
            "coreutils",
            "git",
            "gcc",
            "wget",
            "gnutar",
            "gzip",
            "gawk",
            "sed",
            "diffutils",
            "findutils",
            "grep",
            "ripgrep",
            "python3",
            "procps",
            "patch",
            "file",
        ]
    );
    for name in ASKED {
        // Wolfi resolves the python3 provider to a versioned package.
        let package = match *name {
            "python3" => "python-3.13",
            other => other,
        };
        assert!(PACKAGES.iter().any(|p| p.name == package), "{name}");
    }
}

#[test]
fn the_script_names_the_repository_and_no_pin() {
    assert!(SCRIPT.contains(&format!("repo={REPOSITORY}\n")));
    assert!(REPOSITORY.contains(HOST));
    for p in BOOT.iter().chain(PACKAGES) {
        assert!(!SCRIPT.contains(&format!("{}={}", p.name, p.version)));
        assert!(!SCRIPT.contains(p.aarch64) && !SCRIPT.contains(p.x86_64));
    }
}

/// ADR n5rb: `apk` installs the checked files alone: no network, no repository, no index.
#[test]
fn apk_installs_the_checked_files_with_no_network() {
    assert!(SCRIPT.contains("--no-network --allow-untrusted \"$@\""));
    assert!(!SCRIPT.contains("--repository"));
    assert!(!SCRIPT.contains("--keys-dir"));
}

/// ADR n5rb: the set holds `linux-headers`, whose names differ only in case in places, so its folder
/// must tell them apart.
#[test]
fn the_userland_needs_a_folder_that_tells_case_apart() {
    assert!(PACKAGES.iter().any(|p| p.name == "linux-headers"));
    assert!(ApkInstaller.needs_case());
}

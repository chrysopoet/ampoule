//! Preflight never installs, changes a pin or grants a host.
use poet_sandbox_policy::parse;
use poet_sandbox_policy::preflight::{check, Gap};
use std::fs;

#[test]
fn missing_pins_tools_and_default_registry_access_are_separate() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    fs::write(project.join("Cargo.toml"), "[workspace]\n").unwrap();
    let lock = project.join("policy.lock");
    let policy = parse("memory_mib=512\ncpus=1\ntoolchains=['rust@1.98.0','userland@2026.12.21']\nhosts=['index.crates.io']").unwrap();
    let cold = check(
        project,
        &policy,
        &lock,
        |_, _| unreachable!(),
        |_| Some(true),
    )
    .unwrap();
    assert!(cold.contains(&Gap::Unlocked("rust@1.98.0".into())));
    assert!(cold.contains(&Gap::Denied("static.crates.io")));
    assert_eq!(cold.len(), 3);
    assert!(!lock.exists());
    let pins = format!(
        "lock = 1\n[[pack]]\nkind='rust'\nversion='1.98.0'\narch='{}'\ndigest='{}'\n",
        std::env::consts::ARCH,
        "1".repeat(64)
    );
    fs::write(&lock, &pins).unwrap();
    let gaps = check(
        project,
        &policy,
        &lock,
        |row, command| {
            assert_eq!(row.version, "1.98.0");
            Some(command != "cargo")
        },
        |_| Some(false),
    )
    .unwrap();
    assert_eq!(
        gaps,
        [
            Gap::Missing("rust@1.98.0".into(), "cargo"),
            Gap::Unlocked("userland@2026.12.21".into())
        ]
    );
    let unknown = check(project, &policy, &lock, |_, _| None, |_| None).unwrap();
    assert!(unknown.contains(&Gap::UnknownImage("rust@1.98.0".into())));
    assert!(unknown.contains(&Gap::UnknownRegistry("static.crates.io")));
    fs::write(project.join("rust-toolchain"), "1.99.0\n").unwrap();
    let changed = check(
        project,
        &policy,
        &lock,
        |_, _| unreachable!(),
        |_| Some(false),
    )
    .unwrap();
    assert!(changed.contains(&Gap::Unselected("rust@1.99.0".into())));
    assert!(changed.contains(&Gap::Unlocked("rust@1.99.0".into())));
    assert_eq!(fs::read_to_string(&lock).unwrap(), pins);
    fs::write(&lock, "bad").unwrap();
    assert!(check(project, &policy, &lock, |_, _| None, |_| None).is_err());
}

#[test]
fn existing_wildcard_covers_registry_and_remotes_do_not_enter_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    fs::write(project.join("package.json"), "{}").unwrap();
    fs::create_dir(project.join(".git")).unwrap();
    fs::write(
        project.join(".git/config"),
        "[remote \"origin\"]\nurl = https://private.test/project\n",
    )
    .unwrap();
    let policy = parse("memory_mib=512\ncpus=1\nhosts=['*.npmjs.org']").unwrap();
    let gaps = check(
        project,
        &policy,
        &project.join("absent"),
        |_, _| None,
        |_| unreachable!(),
    )
    .unwrap();
    assert!(matches!(
        gaps.as_slice(),
        [Gap::Unselected(_), Gap::Unlocked(_)]
    ));
}

//! Run the same offline target script as the native and Linux VM controls.
use super::real;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const GO: &str = "8175eb7c755743b8e3b4981432e93a80021e5c0dd23dfe8582db38d6e3007008";
const BUILD: &str = include_str!("target-build.sh");

#[test]
#[ignore = "signed local runner and pinned Go and userland packs"]
fn linux_arm64() {
    let room = real();
    let source = PathBuf::from(std::env::var_os("POET_SANDBOX_TEST_TOOLCHAINS").unwrap());
    assert!(Command::new("cp")
        .args(["-c", "-R", "-p"])
        .arg(source.join(GO))
        .arg(
            room.home
                .join(".chrysopoet/poet-sandbox/toolchains")
                .join(GO),
        )
        .status()
        .unwrap()
        .success());
    fs::write(
        room.policy.with_extension("lock"),
        format!(
            "lock = 1\n[[pack]]\nkind=\"go\"\nversion=\"1.27.4\"\narch=\"aarch64\"\ndigest=\"{GO}\"\n"
        ),
    )
    .unwrap();
    fs::write(
        &room.policy,
        "memory_mib = 4096\ncpus = 4\ntoolchains = [\"go@1.27.4\"]\n",
    )
    .unwrap();
    let out = room.command(&[], &["sh", "-ec", BUILD]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result["outcome"]["exit"]["code"], 0,
        "{}",
        result["outcome"]
    );
    assert_eq!(
        result["receipt"]["decisions"]["events"],
        serde_json::json!([])
    );
    let stdout = result["outcome"]["stdout"].as_str().unwrap();
    assert!(stdout.starts_with("TARGET "), "{stdout}");
    print!("{stdout}");
}

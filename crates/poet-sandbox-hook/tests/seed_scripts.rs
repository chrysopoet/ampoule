//! Runs the skeleton-copy prefix of each language's fill script in a real `/bin/sh` over
//! temporary repositories to verify that ZERO project source files, `build.rs` scripts,
//! `setup.py` files or `.git/` metadata leak into any seed fill skeleton, and that every
//! dependency installer enforces locked/read-only/no-script/binary-only safety flags.

use std::fs;
use std::path::Path;
use std::process::Command;

use poet_sandbox_hook::seed::{
    GO_FILL_SCRIPT, NODE_NPM_FILL_SCRIPT, NODE_PNPM_FILL_SCRIPT, NODE_YARN_FILL_SCRIPT,
    PYTHON_FILL_SCRIPT, RUST_FILL_SCRIPT, RUST_JOBS_GUARD,
};

fn run_skeleton_prefix(script: &str, work: &Path, skel: &Path) {
    let prefix = script
        .split_once("\ncd \"$skel\"")
        .expect("script has cd $skel")
        .0
        .replace("/tmp/poet-sandbox-seed-rust", &skel.display().to_string())
        .replace("/tmp/poet-sandbox-seed-go", &skel.display().to_string())
        .replace("/tmp/poet-sandbox-seed-node", &skel.display().to_string())
        .replace("/tmp/poet-sandbox-seed-python", &skel.display().to_string())
        .replace("cd /work", &format!("cd '{}'", work.display()));
    let status = Command::new("sh")
        .arg("-c")
        .arg(&prefix)
        .status()
        .expect("run sh");
    assert!(status.success(), "skeleton script failed:\n{prefix}");
}

#[test]
fn rust_skeleton_stubs_every_rs_and_build_rs_and_keeps_manifests() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let skel = dir.path().join("skel");
    fs::create_dir_all(work.join("src")).unwrap();
    fs::create_dir_all(work.join(".git")).unwrap();
    fs::create_dir_all(work.join("target/debug")).unwrap();
    fs::write(work.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    fs::write(work.join("Cargo.lock"), "version = 3\n").unwrap();
    fs::write(
        work.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.89\"\n",
    )
    .unwrap();
    fs::write(
        work.join("build.rs"),
        "fn main() { panic!(\"SECRET_BUILD_SCRIPT\"); }\n",
    )
    .unwrap();
    fs::write(
        work.join("src/lib.rs"),
        "pub const SECRET: &str = \"DO_NOT_LEAK\";\n",
    )
    .unwrap();
    fs::write(work.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(work.join("target/debug/old.rs"), "stale\n").unwrap();

    run_skeleton_prefix(RUST_FILL_SCRIPT, &work, &skel);

    assert!(skel.join("Cargo.toml").is_file());
    assert!(skel.join("Cargo.lock").is_file());
    assert!(skel.join("rust-toolchain.toml").is_file());
    assert!(!skel.join(".git").exists());
    assert!(!skel.join("target").exists());

    let stub_lib = fs::read_to_string(skel.join("src/lib.rs")).unwrap();
    let stub_build = fs::read_to_string(skel.join("build.rs")).unwrap();
    assert!(!stub_lib.contains("DO_NOT_LEAK"));
    assert!(!stub_build.contains("SECRET_BUILD_SCRIPT"));
    assert!(stub_build.contains("fn main()"));
    assert!(RUST_FILL_SCRIPT.contains("cargo fetch --locked"));
}

#[test]
fn go_skeleton_copies_only_module_files_and_zero_go_sources() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let skel = dir.path().join("skel");
    fs::create_dir_all(work.join("cmd/app")).unwrap();
    fs::create_dir_all(work.join("vendor/pkg")).unwrap();
    fs::write(work.join("go.mod"), "module demo\ngo 1.24\n").unwrap();
    fs::write(work.join("go.sum"), "dep v1 h1:x=\n").unwrap();
    fs::write(work.join("cmd/app/main.go"), "package main // SECRET\n").unwrap();
    fs::write(work.join("vendor/pkg/go.mod"), "module vendored\n").unwrap();

    run_skeleton_prefix(GO_FILL_SCRIPT, &work, &skel);

    assert!(skel.join("go.mod").is_file());
    assert!(skel.join("go.sum").is_file());
    assert!(!skel.join("cmd/app/main.go").exists());
    assert!(!skel.join("vendor").exists());
    assert!(GO_FILL_SCRIPT.contains("go mod download"));
    assert!(GO_FILL_SCRIPT.contains("go mod verify"));
}

#[test]
fn node_skeletons_copy_only_manifests_and_always_ignore_lifecycle_scripts() {
    for (script, lockfile, expected_flag) in [
        (
            NODE_NPM_FILL_SCRIPT,
            "package-lock.json",
            "npm ci --ignore-scripts",
        ),
        (
            NODE_PNPM_FILL_SCRIPT,
            "pnpm-lock.yaml",
            "pnpm install --frozen-lockfile --ignore-scripts",
        ),
        (
            NODE_YARN_FILL_SCRIPT,
            "yarn.lock",
            "yarn install --frozen-lockfile --ignore-scripts",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let skel = dir.path().join("skel");
        fs::create_dir_all(work.join("src")).unwrap();
        fs::create_dir_all(work.join("node_modules/a")).unwrap();
        fs::write(work.join("package.json"), "{\"name\":\"demo\"}\n").unwrap();
        fs::write(work.join(lockfile), "locked\n").unwrap();
        fs::write(work.join("src/index.js"), "console.log('SECRET');\n").unwrap();
        fs::write(work.join("node_modules/a/package.json"), "{}\n").unwrap();

        run_skeleton_prefix(script, &work, &skel);

        assert!(skel.join("package.json").is_file());
        assert!(skel.join(lockfile).is_file());
        assert!(!skel.join("src/index.js").exists());
        assert!(!skel.join("node_modules").exists());
        assert!(script.contains(expected_flag));
        assert!(
            script.contains("mkdir -p /work/node_modules"),
            "zero-dependency installs must still leave /work/node_modules for poet-sandbox seed make"
        );
    }
}

#[test]
fn python_skeleton_copies_only_manifests_and_enforces_binary_wheels() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let skel = dir.path().join("skel");
    fs::create_dir_all(work.join("pkg")).unwrap();
    fs::write(work.join("requirements.txt"), "pytest==8.3.0\n").unwrap();
    fs::write(work.join("pyproject.toml"), "[project]\nname = \"demo\"\n").unwrap();
    fs::write(
        work.join("setup.py"),
        "raise RuntimeError('MUST_NOT_COPY')\n",
    )
    .unwrap();
    fs::write(work.join("pkg/app.py"), "SECRET = 1\n").unwrap();

    run_skeleton_prefix(PYTHON_FILL_SCRIPT, &work, &skel);

    assert!(skel.join("requirements.txt").is_file());
    assert!(skel.join("pyproject.toml").is_file());
    assert!(!skel.join("setup.py").exists());
    assert!(!skel.join("pkg/app.py").exists());
    assert!(PYTHON_FILL_SCRIPT.contains("--only-binary=:all:"));
    assert!(PYTHON_FILL_SCRIPT.contains("--only-binary :all:"));
}

#[test]
fn rust_jobs_guard_caps_jobs_from_meminfo_and_preserves_caller_override() {
    let dir = tempfile::tempdir().unwrap();
    let meminfo = dir.path().join("meminfo");
    let guard = RUST_JOBS_GUARD.replace("/proc/meminfo", &meminfo.display().to_string());

    for (mem_kb, expected) in [(1_048_576, "1"), (2_048_000, "2"), (4_096_000, "5")] {
        fs::write(&meminfo, format!("MemTotal:       {mem_kb} kB\n")).unwrap();
        let out = Command::new("sh")
            .arg("-c")
            .arg(format!("{guard}; printf '%s' \"$CARGO_BUILD_JOBS\""))
            .env_remove("CARGO_BUILD_JOBS")
            .output()
            .expect("run sh");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    }

    // Explicit caller value is never overwritten.
    fs::write(&meminfo, "MemTotal:       2048000 kB\n").unwrap();
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!("{guard}; printf '%s' \"$CARGO_BUILD_JOBS\""))
        .env("CARGO_BUILD_JOBS", "6")
        .output()
        .expect("run sh");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "6");
    assert!(RUST_FILL_SCRIPT.contains("CARGO_BUILD_JOBS"));
}

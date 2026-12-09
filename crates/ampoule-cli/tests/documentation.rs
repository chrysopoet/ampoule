//! The documentation rules, checked on every test run: the main README is short and links every
//! component's README, every component has one, and the golden path of the main README is run for
//! real, so it cannot go stale unseen.

use std::fs;
use std::path::{Path, PathBuf};

/// The most lines the main README may have. The principle's guide is about 50; this is the limit.
const MAX_MAIN_README_LINES: usize = 60;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn main_readme() -> String {
    fs::read_to_string(repository().join("README.md")).expect("the main README")
}

#[test]
fn the_main_readme_is_short() {
    let lines = main_readme().lines().count();
    assert!(
        lines <= MAX_MAIN_README_LINES,
        "the main README has {lines} lines; move detail to the README of the component that owns it"
    );
}

#[test]
fn every_component_has_a_readme_that_the_main_readme_links() {
    let main = main_readme();
    let mut names: Vec<String> = fs::read_dir(repository().join("crates"))
        .expect("read crates/")
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("Cargo.toml").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 23, "found {names:?}");
    for name in names {
        let readme = repository().join("crates").join(&name).join("README.md");
        let text = fs::read_to_string(&readme)
            .unwrap_or_else(|_| panic!("component {name} has no README.md"));
        assert!(
            text.trim().len() > 100,
            "the README of {name} is hardly written"
        );
        assert!(
            main.contains(&format!("(crates/{name}/README.md)")),
            "the main README does not link crates/{name}/README.md"
        );
    }
}

/// The text of the first `sh` block under the heading "Golden path".
#[cfg(target_os = "macos")]
fn golden_path() -> String {
    let readme = main_readme();
    let after_heading = readme
        .split("## Golden path")
        .nth(1)
        .expect("a 'Golden path' heading");
    let block = after_heading
        .split("```sh\n")
        .nth(1)
        .expect("an sh block under the heading");
    block
        .split("\n```")
        .next()
        .expect("the end of the block")
        .to_string()
}

/// The golden path, run for real in a project of a home of its own: the policy is made, and the
/// command runs in a microVM. The base image is cloned from the user's home when it is there, as a
/// first use would fetch it. Like the other real runs, it needs libkrun, and the runner built and
/// signed with the hypervisor entitlement:
///
/// ```sh
/// cargo build --workspace
/// cargo test -p ampoule-cli --test documentation -- --ignored
/// ```
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs libkrun, the image and the hypervisor entitlement"]
fn the_golden_path_of_the_main_readme_runs() {
    use std::process::{Command, Stdio};

    let scratch = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(scratch.path()).unwrap();
    let project = home.join("project");
    fs::create_dir_all(project.join(".git")).unwrap();
    let binary = Path::new(env!("CARGO_BIN_EXE_ampoule"));
    let runner = binary.with_file_name("ampoule-krun-runner");
    let entitlements =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ampoule-krun/hypervisor.entitlements");
    let signed = Command::new("codesign")
        .args(["-s", "-", "-f", "--entitlements"])
        .arg(&entitlements)
        .arg(&runner)
        .status()
        .unwrap();
    assert!(
        signed.success(),
        "the runner must be built: cargo build --workspace"
    );
    // The image the default policy pins, from the user's home, where a first use keeps it.
    let digest = ampoule_policy::base_image_digest(std::env::consts::ARCH);
    if let (Some(digest), Some(user_home)) = (digest, std::env::var_os("HOME")) {
        let image = Path::new(&user_home)
            .join(".chrysopoet/ampoule/images")
            .join(&digest);
        if image.exists() {
            let images = home.join(".chrysopoet/ampoule/images");
            fs::create_dir_all(&images).unwrap();
            let cloned = Command::new("cp")
                .args(["-c", "-R", "-p"])
                .arg(&image)
                .arg(&images)
                .status()
                .unwrap();
            assert!(cloned.success());
        }
    }
    // The runner loads ampoule's own libkrun from the home's data folder (ADR 0056): the one
    // `libkrun/build` made for this user, linked into the test's home.
    let built = std::env::home_dir()
        .unwrap()
        .join(".chrysopoet/ampoule/libkrun");
    assert!(built.is_dir(), "build libkrun first: libkrun/build");
    fs::create_dir_all(home.join(".chrysopoet/ampoule")).unwrap();
    std::os::unix::fs::symlink(&built, home.join(".chrysopoet/ampoule/libkrun")).unwrap();
    let path = format!(
        "{}:{}",
        binary.parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new("sh")
        .args(["-ec", &golden_path()])
        .current_dir(&project)
        .env("PATH", &path)
        .env("HOME", &home)
        // A user runs it on a terminal, where the workspace's policy is read; the test stands in
        // for one.
        .env("AMPOULE_ASSUME_TERMINAL", "1")
        .stdin(Stdio::null())
        .output()
        .expect("run sh");
    let (out, err) = (
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    );
    assert!(
        output.status.success(),
        "the golden path failed:\n{out}\n{err}"
    );
    assert!(
        out.contains("hello"),
        "the command's output is shown:\n{out}"
    );
    assert!(
        err.contains("changes: 1 added"),
        "the change is reported:\n{err}"
    );
    assert!(
        !project.join("note.txt").exists(),
        "the change is not applied without --apply"
    );
}

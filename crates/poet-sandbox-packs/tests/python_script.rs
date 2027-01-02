//! The Python script, run on this machine against stand-ins that fail on demand: `wget` serves the
//! project's refs and releases from a folder, and `uname` names the guest's architecture (ADR
//! w5p3). Unix only: the script is a POSIX shell script for the install world.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use poet_sandbox_packs::python::SCRIPT;

const REPO: &str = "https://github.com/astral-sh/python-build-standalone";

const FAKE_WGET: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
# wget -q -O OUT URL: serves the refs as $FAKE_SERVED/refs and a release's file as
# $FAKE_SERVED/TAG/FILE, and logs the URL.
u="$4"
echo "$u" >> "$FAKE_SERVED/urls"
case "$u" in
    https://github.com/astral-sh/python-build-standalone.git/info/refs\?service=git-upload-pack) f="$FAKE_SERVED/refs" ;;
    https://github.com/astral-sh/python-build-standalone/releases/download/*) f="$FAKE_SERVED/${u#*/releases/download/}" ;;
    *) exit 8 ;;
esac
[ -f "$f" ] || exit 8
cp "$f" "$3"
"#;

/// `sha256sum` where the system has only `shasum`, as macOS does.
const FAKE_SHA256SUM: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
if command -v shasum >/dev/null 2>&1; then exec shasum -a 256 "$@"; fi
for p in /usr/bin/sha256sum /bin/sha256sum; do [ -x "$p" ] && exec "$p" "$@"; done
exit 127
"#;

const TRIPLE: &str = "aarch64-unknown-linux-gnu";

struct Setup {
    dir: tempfile::TempDir,
    bin: PathBuf,
    served: PathBuf,
    pack: PathBuf,
}

fn write_program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn sha256(bin: &Path, file: &Path) -> String {
    let out = Command::new(bin.join("sha256sum"))
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()[..64].to_string()
}

fn archive(version: &str, tag: &str) -> String {
    format!("cpython-{version}+{tag}-{TRIPLE}-install_only_stripped.tar.gz")
}

impl Setup {
    /// Stand-ins for the given machine, and refs naming `tags` (in no order, with an annotated
    /// tag's peeled line and a branch that are not releases).
    fn new(machine: &str, tags: &[&str]) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let served = dir.path().join("served");
        let pack = dir.path().join("pack");
        for d in [&bin, &served, &pack] {
            fs::create_dir_all(d).unwrap();
        }
        write_program(&bin.join("wget"), FAKE_WGET);
        write_program(&bin.join("sha256sum"), FAKE_SHA256SUM);
        write_program(&bin.join("uname"), &format!("#!/bin/sh\necho {machine}\n"));
        let sha = "1".repeat(40);
        let mut refs = format!("001e# service=git-upload-pack\n0000015c{sha} HEAD\0multi_ack side-band-64k\n003f{sha} refs/heads/main\n");
        for tag in tags {
            refs.push_str(&format!("0040{sha} refs/tags/{tag}\n"));
            refs.push_str(&format!("0043{sha} refs/tags/{tag}^{{}}\n"));
        }
        refs.push_str("0000");
        fs::write(served.join("refs"), refs).unwrap();
        Setup {
            dir,
            bin,
            served,
            pack,
        }
    }

    /// A release `tag` with a `SHA256SUMS` naming the archives of `versions` (and a stripped and
    /// an x86_64 archive of each, which the script must not take). The archive of `built` is
    /// served, one top folder `python` holding `bin/python3` and `extra` files beside it.
    fn release(&self, tag: &str, versions: &[&str], built: Option<(&str, &[&str])>) {
        let folder = self.served.join(tag);
        fs::create_dir_all(&folder).unwrap();
        let mut sums = String::new();
        for v in versions {
            sums.push_str(&format!(
                "{}  cpython-{v}+{tag}-{TRIPLE}-install_only.tar.gz\n",
                "2".repeat(64)
            ));
            sums.push_str(&format!(
                "{}  cpython-{v}+{tag}-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz\n",
                "3".repeat(64)
            ));
            let mut sum = "4".repeat(64);
            if let Some((b, extra)) = built.filter(|(b, _)| b == v) {
                let tree = self.dir.path().join(format!("tree-{tag}"));
                let top = tree.join("python");
                fs::create_dir_all(top.join("bin")).unwrap();
                write_program(
                    &top.join("bin/python3"),
                    &format!("#!/bin/sh\necho Python {b}\n"),
                );
                fs::write(top.join("share-E"), "E").unwrap();
                fs::write(top.join("share-e"), "e").unwrap();
                for name in extra {
                    fs::write(tree.join(name), "extra").unwrap();
                }
                let made = Command::new("tar")
                    .arg("-czf")
                    .arg(folder.join(archive(b, tag)))
                    .arg("-C")
                    .arg(&tree)
                    .arg(".")
                    .status()
                    .unwrap();
                assert!(made.success());
                sum = sha256(&self.bin, &folder.join(archive(b, tag)));
            }
            sums.push_str(&format!("{sum}  {}\n", archive(v, tag)));
        }
        fs::write(folder.join("SHA256SUMS"), sums).unwrap();
    }

    fn run(&self, version: &str) -> i32 {
        let path =
            poet_sandbox_packs::testkit::tools_path(&self.bin, poet_sandbox_packs::python::TOOLS);
        Command::new("sh")
            .args(["-c", SCRIPT, "poet-packs-python", version])
            .current_dir(&self.pack)
            .env("PATH", path)
            .env("FAKE_PATH", std::env::var_os("PATH").unwrap())
            .env("FAKE_SERVED", &self.served)
            .status()
            .unwrap()
            .code()
            .unwrap_or(-1)
    }

    fn urls(&self) -> Vec<String> {
        fs::read_to_string(self.served.join("urls"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.strip_prefix(REPO).unwrap_or(l).to_string())
            .collect()
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn the_oldest_match_can_cross_into_a_partial_second_batch() {
    let tags = [
        "20261207", "20261206", "20261205", "20261204", "20261203", "20261202", "20261201",
    ];
    let s = Setup::new("aarch64", &tags);
    for tag in &tags[..4] {
        s.release(tag, &["3.13.19"], None);
    }
    s.release(tags[4], &["3.13.18"], None);
    s.release(tags[5], &["3.13.18"], Some(("3.13.18", &[])));
    s.release(tags[6], &["3.13.17"], None);
    assert_eq!(s.run("3.13.18"), 0);
    assert_eq!(names(&s.pack), ["python"]);
    assert_eq!(s.urls().len(), tags.len() + 2);
}

#[test]
fn a_missing_manifest_in_the_second_batch_cannot_reuse_the_first_batch() {
    let tags = [
        "20261206", "20261205", "20261204", "20261203", "20261202", "20261201",
    ];
    let s = Setup::new("aarch64", &tags);
    for tag in &tags[..5] {
        s.release(tag, &["3.13.18"], None);
    }
    assert_ne!(s.run("3.13.18"), 0);
    assert_eq!(s.urls().len(), tags.len() + 1);
}

#[test]
fn the_pack_is_the_python_folder_of_the_oldest_release_that_has_the_version() {
    let s = Setup::new("aarch64", &["20261110", "20261211", "20261201", "20261123"]);
    s.release("20261211", &["3.12.16", "3.13.18"], None);
    s.release("20261201", &["3.12.16", "3.13.18"], None);
    s.release("20261123", &["3.12.16", "3.13.18"], Some(("3.13.18", &[])));
    s.release("20261110", &["3.12.15", "3.13.17"], None);
    assert_eq!(s.run("3.13.18"), 0);
    assert_eq!(names(&s.pack), ["python"]);
    assert!(s.pack.join("python/bin/python3").is_file());
    // The releases are fetched at once, so their order in the log is not fixed.
    let mut urls = s.urls();
    urls.sort();
    let mut expected = vec![
        ".git/info/refs?service=git-upload-pack".to_string(),
        "/releases/download/20261211/SHA256SUMS".to_string(),
        "/releases/download/20261201/SHA256SUMS".to_string(),
        "/releases/download/20261123/SHA256SUMS".to_string(),
        "/releases/download/20261110/SHA256SUMS".to_string(),
        format!(
            "/releases/download/20261123/{}",
            archive("3.13.18", "20261123")
        ),
    ];
    expected.sort();
    assert_eq!(urls, expected);
}

#[test]
fn a_release_the_walk_does_not_reach_may_fail_to_serve_its_sums_without_failing_the_install() {
    let s = Setup::new(
        "aarch64",
        &["20261211", "20261201", "20261110", "20261001", "20260901"],
    );
    s.release("20261211", &["3.13.18"], None);
    s.release("20261201", &["3.13.18"], Some(("3.13.18", &[])));
    s.release("20261110", &["3.13.17"], None);
    // 20261001 and 20260901 serve no SHA256SUMS: the walk stops at 20261110, below the version.
    assert_eq!(s.run("3.13.18"), 0);
    assert!(s.pack.join("python/bin/python3").is_file());
}

#[test]
fn an_older_version_is_found_past_newer_releases_and_the_walk_stops_below_it() {
    let s = Setup::new("aarch64", &["20261211", "20261110", "20261001", "20260901"]);
    s.release("20261211", &["3.13.18"], None);
    s.release("20261110", &["3.13.17"], Some(("3.13.17", &[])));
    s.release("20261001", &["3.13.16"], None);
    assert_eq!(s.run("3.13.17"), 0);
    assert!(s.pack.join("python/bin/python3").is_file());
    let urls = s.urls();
    assert!(urls.contains(&"/releases/download/20261001/SHA256SUMS".to_string()));
}

#[test]
fn a_version_no_release_holds_fails_once_a_release_is_below_it() {
    let s = Setup::new("aarch64", &["20261211", "20261110", "20261001"]);
    s.release("20261211", &["3.13.18"], None);
    s.release("20261110", &["3.13.16"], None);
    assert_eq!(s.run("3.13.17"), 1);
    assert!(!s.pack.join("python").exists());
}

#[test]
fn a_minor_missing_from_newer_releases_is_looked_for_further_back() {
    let s = Setup::new("aarch64", &["20261211", "20250101"]);
    s.release("20261211", &["3.13.18"], None);
    s.release("20250101", &["3.8.20"], Some(("3.8.20", &[])));
    assert_eq!(s.run("3.8.20"), 0);
    assert!(s.pack.join("python/bin/python3").is_file());
}

#[test]
fn an_archive_that_differs_from_its_checksum_stops_before_unpacking() {
    let s = Setup::new("aarch64", &["20261211"]);
    s.release("20261211", &["3.13.18"], Some(("3.13.18", &[])));
    let sums = s.served.join("20261211/SHA256SUMS");
    let text = fs::read_to_string(&sums).unwrap();
    let real = sha256(
        &s.bin,
        &s.served
            .join("20261211")
            .join(archive("3.13.18", "20261211")),
    );
    fs::write(&sums, text.replace(&real, &"0".repeat(64))).unwrap();
    assert_eq!(s.run("3.13.18"), 1);
    assert!(!s.pack.join("python").exists());
}

#[test]
fn a_failing_fetch_during_the_walk_fails_the_install() {
    let s = Setup::new("aarch64", &["20261211", "20261201"]);
    s.release("20261211", &["3.13.18"], Some(("3.13.18", &[])));
    assert_ne!(s.run("3.13.18"), 0, "20261201 has no SHA256SUMS to serve");
    assert!(!s.pack.join("python").exists());
}

#[test]
fn an_archive_with_more_than_its_python_folder_fails_the_install() {
    let s = Setup::new("aarch64", &["20261211"]);
    s.release("20261211", &["3.13.18"], Some(("3.13.18", &["README"])));
    assert_ne!(s.run("3.13.18"), 0);
    assert!(!s.pack.join("python").exists());
}

#[test]
fn x86_64_looks_for_the_x86_64_archive() {
    let s = Setup::new("x86_64", &["20261211"]);
    s.release("20261211", &["3.13.18"], None);
    assert_ne!(
        s.run("3.13.18"),
        0,
        "the stand-in names an x86_64 archive but serves none"
    );
    assert!(s.urls().last().unwrap().ends_with(
        "cpython-3.13.18+20261211-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz"
    ));
}

#[test]
fn an_architecture_with_no_build_fails_before_fetching() {
    let s = Setup::new("riscv64", &["20261211"]);
    assert_eq!(s.run("3.13.18"), 1);
    assert!(s.urls().is_empty());
}

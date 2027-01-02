//! The Go script, run on this machine against stand-ins that fail on demand: `wget` serves files
//! from a folder, and `uname` names the guest's architecture (ADR 7f78). Unix only: the script is
//! a POSIX shell script for the install world.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use poet_sandbox_packs::go::SCRIPT;

const FAKE_WGET: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
# wget -q -O OUT URL: copies the file named by the URL's last part from $FAKE_SERVED, and logs the URL.
echo "$4" >> "$FAKE_SERVED/urls"
[ -f "$FAKE_SERVED/${4##*/}" ] || exit 8
cp "$FAKE_SERVED/${4##*/}" "$3"
"#;

/// `sha256sum` where the system has only `shasum`, as macOS does.
const FAKE_SHA256SUM: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
if command -v shasum >/dev/null 2>&1; then exec shasum -a 256 "$@"; fi
for p in /usr/bin/sha256sum /bin/sha256sum; do [ -x "$p" ] && exec "$p" "$@"; done
exit 127
"#;

const ARCHIVE: &str = "go1.27.4.linux-arm64.tar.gz";

struct Setup {
    _dir: tempfile::TempDir,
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

/// A served archive with one top folder `go` holding `bin/go` and `VERSION`, plus `extra` files
/// beside it, and a `.sha256` with its real SHA-256 (as Go serves it, the digest alone) unless
/// `sum` is given.
fn setup(machine: &str, extra: &[&str], sum: Option<&str>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let served = dir.path().join("served");
    let pack = dir.path().join("pack");
    let tree = dir.path().join("tree");
    let top = tree.join("go");
    for d in [&bin, &served, &pack, &top.join("bin")] {
        fs::create_dir_all(d).unwrap();
    }
    write_program(&bin.join("wget"), FAKE_WGET);
    write_program(&bin.join("sha256sum"), FAKE_SHA256SUM);
    write_program(&bin.join("uname"), &format!("#!/bin/sh\necho {machine}\n"));
    write_program(&top.join("bin/go"), "#!/bin/sh\necho go1.27.4\n");
    fs::write(top.join("VERSION"), "go1.27.4\n").unwrap();
    for name in extra {
        fs::write(tree.join(name), "extra").unwrap();
    }
    let made = Command::new("tar")
        .arg("-czf")
        .arg(served.join(ARCHIVE))
        .arg("-C")
        .arg(&tree)
        .arg(".")
        .status()
        .unwrap();
    assert!(made.success());
    let real = sha256(&bin, &served.join(ARCHIVE));
    fs::write(
        served.join(format!("{ARCHIVE}.sha256")),
        sum.unwrap_or(&real),
    )
    .unwrap();
    Setup {
        _dir: dir,
        bin,
        served,
        pack,
    }
}

fn run(s: &Setup, version: &str) -> i32 {
    let path = poet_sandbox_packs::testkit::tools_path(&s.bin, poet_sandbox_packs::go::TOOLS);
    Command::new("sh")
        .args(["-c", SCRIPT, "poet-packs-go", version])
        .current_dir(&s.pack)
        .env("PATH", path)
        .env("FAKE_PATH", std::env::var_os("PATH").unwrap())
        .env("FAKE_SERVED", &s.served)
        .status()
        .unwrap()
        .code()
        .unwrap_or(-1)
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
fn the_pack_is_the_go_folder_with_nothing_of_the_download() {
    let s = setup("aarch64", &[], None);
    assert_eq!(run(&s, "1.27.4"), 0);
    assert_eq!(names(&s.pack), ["go"]);
    assert!(s.pack.join("go/bin/go").is_file());
    let urls = fs::read_to_string(s.served.join("urls")).unwrap();
    assert_eq!(
        urls,
        format!("https://dl.google.com/go/{ARCHIVE}\nhttps://dl.google.com/go/{ARCHIVE}.sha256\n")
    );
}

#[test]
fn an_archive_that_differs_from_its_checksum_stops_before_unpacking() {
    let s = setup("aarch64", &[], Some(&"0".repeat(64)));
    assert_eq!(run(&s, "1.27.4"), 1);
    assert!(!s.pack.join("go").exists());
}

#[test]
fn an_empty_checksum_stops_before_unpacking() {
    let s = setup("aarch64", &[], Some(""));
    assert_eq!(run(&s, "1.27.4"), 1);
    assert!(!s.pack.join("go").exists());
}

#[test]
fn x86_64_fetches_the_amd64_archive() {
    let s = setup("x86_64", &[], None);
    assert_ne!(run(&s, "1.27.4"), 0, "the stand-in serves only arm64");
    let urls = fs::read_to_string(s.served.join("urls")).unwrap();
    assert_eq!(
        urls.lines().next().unwrap(),
        "https://dl.google.com/go/go1.27.4.linux-amd64.tar.gz"
    );
}

#[test]
fn an_architecture_with_no_build_fails_before_fetching() {
    let s = setup("riscv64", &[], None);
    assert_eq!(run(&s, "1.27.4"), 1);
    assert!(!s.served.join("urls").exists());
}

#[test]
fn a_failing_fetch_fails_the_install() {
    let s = setup("aarch64", &[], None);
    fs::remove_file(s.served.join(format!("{ARCHIVE}.sha256"))).unwrap();
    assert_ne!(run(&s, "1.27.4"), 0);
    assert!(!s.pack.join("go").exists());
}

#[test]
fn an_archive_with_more_than_its_go_folder_fails_the_install() {
    let s = setup("aarch64", &["README"], None);
    assert_ne!(run(&s, "1.27.4"), 0);
    assert!(!s.pack.join("go").exists());
}

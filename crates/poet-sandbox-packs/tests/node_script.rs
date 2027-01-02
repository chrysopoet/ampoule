//! The Node script, run on this machine against stand-ins that fail on demand: `wget` serves files
//! from a folder, and `uname` names the guest's architecture (ADR c3wr). Unix only: the script is
//! a POSIX shell script for the install world.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use poet_sandbox_packs::node::SCRIPT;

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

const ARCHIVE: &str = "node-v26.14.0-linux-arm64.tar.gz";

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

/// A served archive with one top folder holding `bin/node`, `lib/x.js` and `LICENSE`, plus
/// `extra` files in the top folder, and a `SHASUMS256.txt` with its real SHA-256 unless `sum` is
/// given.
fn setup(machine: &str, extra: &[&str], sum: Option<&str>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let served = dir.path().join("served");
    let pack = dir.path().join("pack");
    let tree = dir.path().join("tree");
    let top = tree.join("node-v26.14.0-linux-arm64");
    for d in [&bin, &served, &pack, &top.join("bin"), &top.join("lib")] {
        fs::create_dir_all(d).unwrap();
    }
    write_program(&bin.join("wget"), FAKE_WGET);
    write_program(&bin.join("sha256sum"), FAKE_SHA256SUM);
    write_program(&bin.join("uname"), &format!("#!/bin/sh\necho {machine}\n"));
    write_program(&top.join("bin/node"), "#!/bin/sh\necho v26.14.0\n");
    fs::write(top.join("lib/x.js"), "x").unwrap();
    fs::write(top.join("LICENSE"), "MIT").unwrap();
    for name in extra {
        fs::write(top.join(name), "extra").unwrap();
    }
    let made = Command::new("tar")
        .arg("-czf")
        .arg(served.join(ARCHIVE))
        .arg("-C")
        .arg(&tree)
        .arg("node-v26.14.0-linux-arm64")
        .status()
        .unwrap();
    assert!(made.success());
    let real = sha256(&bin, &served.join(ARCHIVE));
    let sums = format!(
        "{}  node-v26.14.0-linux-x64.tar.gz\n{}  {ARCHIVE}\n{}  node-v26.14.0.tar.gz\n",
        "1".repeat(64),
        sum.unwrap_or(&real),
        "2".repeat(64)
    );
    fs::write(served.join("SHASUMS256.txt"), sums).unwrap();
    Setup {
        _dir: dir,
        bin,
        served,
        pack,
    }
}

fn run(s: &Setup, version: &str) -> i32 {
    let path = poet_sandbox_packs::testkit::tools_path(&s.bin, poet_sandbox_packs::node::TOOLS);
    Command::new("sh")
        .args(["-c", SCRIPT, "poet-packs-node", version])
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
fn the_pack_is_the_top_folder_with_nothing_of_the_download() {
    let s = setup("aarch64", &[], None);
    assert_eq!(run(&s, "26.14.0"), 0);
    assert_eq!(names(&s.pack), ["LICENSE", "bin", "lib"]);
    assert!(s.pack.join("bin/node").is_file());
    let urls = fs::read_to_string(s.served.join("urls")).unwrap();
    assert_eq!(
        urls,
        format!("https://nodejs.org/dist/v26.14.0/{ARCHIVE}\nhttps://nodejs.org/dist/v26.14.0/SHASUMS256.txt\n")
    );
}

#[test]
fn an_archive_that_differs_from_its_checksum_stops_before_unpacking() {
    let s = setup("aarch64", &[], Some(&"0".repeat(64)));
    assert_eq!(run(&s, "26.14.0"), 1);
    assert!(!s.pack.join("bin").exists());
}

#[test]
fn an_archive_with_no_line_in_the_checksums_stops_before_unpacking() {
    let s = setup("aarch64", &[], None);
    fs::write(
        s.served.join("SHASUMS256.txt"),
        format!("{}  other.tar.gz\n", "1".repeat(64)),
    )
    .unwrap();
    assert_eq!(run(&s, "26.14.0"), 1);
    assert!(!s.pack.join("bin").exists());
}

#[test]
fn x86_64_fetches_the_x64_archive() {
    let s = setup("x86_64", &[], None);
    assert_ne!(run(&s, "26.14.0"), 0, "the stand-in serves only arm64");
    let urls = fs::read_to_string(s.served.join("urls")).unwrap();
    assert_eq!(
        urls.lines().next().unwrap(),
        "https://nodejs.org/dist/v26.14.0/node-v26.14.0-linux-x64.tar.gz"
    );
}

#[test]
fn an_architecture_with_no_build_fails_before_fetching() {
    let s = setup("riscv64", &[], None);
    assert_eq!(run(&s, "26.14.0"), 1);
    assert!(!s.served.join("urls").exists());
}

#[test]
fn a_failing_fetch_fails_the_install() {
    let s = setup("aarch64", &[], None);
    fs::remove_file(s.served.join("SHASUMS256.txt")).unwrap();
    assert_ne!(run(&s, "26.14.0"), 0);
    assert!(!s.pack.join("bin").exists());
}

#[test]
fn a_hidden_file_left_in_the_top_folder_fails_the_install() {
    let s = setup("aarch64", &[".hidden"], None);
    assert_ne!(run(&s, "26.14.0"), 0);
}

//! The userland's script, run on this machine against stand-ins that fail on demand: `wget`
//! serves files from a folder, the boot file holds an `apk` that writes the database of the files
//! it is given, and each package file holds its own `name=version` (ADR n5rb). Unix only: the script is a POSIX shell script for the install world.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use poet_sandbox_packs::apk::SCRIPT;

/// A stand-in `apk`: writes `lib/apk/db/installed` under `--root` with the `name=version` each
/// file argument holds, plus `FAKE_APK_EXTRA` when set, and a `usr/bin/sh`. Records its arguments
/// in `$FAKE_SERVED/apk-args`. Exits `FAKE_APK_EXIT` when set.
const FAKE_APK: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
printf '%s\n' "$@" > "$FAKE_SERVED/apk-args"
[ -z "${FAKE_APK_EXIT:-}" ] || exit "$FAKE_APK_EXIT"
root=
while [ $# -gt 0 ]; do
    case $1 in
        --root) root=$2; shift 2 ;;
        add|--*) shift ;;
        *) break ;;
    esac
done
mkdir -p "$root/lib/apk/db" "$root/usr/bin"
: > "$root/lib/apk/db/installed"
for f in "$@"; do
    p=$(cat "$f")
    printf 'P:%s\nV:%s\n\n' "${p%%=*}" "${p#*=}" >> "$root/lib/apk/db/installed"
done
for p in ${FAKE_APK_EXTRA:-}; do
    printf 'P:%s\nV:%s\n\n' "${p%%=*}" "${p#*=}" >> "$root/lib/apk/db/installed"
done
echo sh > "$root/usr/bin/sh"
mkdir -p "$root/etc" "$root/var/empty"
echo secret > "$root/etc/shadow"
chmod 000 "$root/etc/shadow"
chmod 000 "$root/var/empty"
"#;

const FAKE_WGET: &str = r#"#!/bin/sh
PATH=${FAKE_PATH:-$PATH}
# wget -q -O OUT URL: copies the file named by the URL's last part from $FAKE_SERVED, and
# records that name in $FAKE_SERVED/wget-calls.
printf '%s\n' "${4##*/}" >> "$FAKE_SERVED/wget-calls"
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

struct Setup {
    _dir: tempfile::TempDir,
    bin: PathBuf,
    served: PathBuf,
    held: PathBuf,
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

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let served = dir.path().join("served");
    let held = dir.path().join("held");
    let pack = dir.path().join("pack");
    let boot_tree = dir.path().join("boot-tree");
    for d in [&bin, &served, &held, &pack, &boot_tree.join("usr/bin")] {
        fs::create_dir_all(d).unwrap();
    }
    write_program(&bin.join("wget"), FAKE_WGET);
    write_program(&bin.join("sha256sum"), FAKE_SHA256SUM);
    write_program(&boot_tree.join("usr/bin/apk"), FAKE_APK);
    for p in PACKAGES {
        let (name, version) = p.split_once('=').unwrap();
        fs::write(served.join(format!("{name}-{version}.apk")), p).unwrap();
    }
    let made = Command::new("tar")
        .arg("-czf")
        .arg(served.join("apk-tools-0-r0.apk"))
        .arg("-C")
        .arg(&boot_tree)
        .arg("usr")
        .status()
        .unwrap();
    assert!(made.success());
    Setup {
        _dir: dir,
        bin,
        served,
        held,
        pack,
    }
}

/// Every file the tests install: the boot file, then each package's.
const FILES: [&str; 3] = ["apk-tools-0-r0.apk", "dash-1-r0.apk", "bash-2-r1.apk"];

/// Moves every served file into the held folder, so a fetch of any of them fails.
fn hold_all(s: &Setup) {
    for file in FILES {
        fs::rename(s.served.join(file), s.held.join(file)).unwrap();
    }
}

/// The packages the tests install, as `name=version`.
const PACKAGES: [&str; 2] = ["dash=1-r0", "bash=2-r1"];

/// Runs the script in `pack` with each file's real SHA-256, unless `wrong` names a file (the boot
/// file `apk-tools-0-r0.apk` or a package's) whose pin is given as zeros, and with `extra`
/// arguments after the packages. A file is pinned from the served folder, or from the held
/// folder when it is held alone.
fn run(s: &Setup, wrong: Option<&str>, extra: &[&str], env: &[(&str, &str)]) -> i32 {
    let pin = |file: &str| {
        if wrong == Some(file) {
            "0".repeat(64)
        } else if s.served.join(file).exists() {
            sha256(&s.bin, &s.served.join(file))
        } else {
            sha256(&s.bin, &s.held.join(file))
        }
    };
    let path = poet_sandbox_packs::testkit::tools_path(&s.bin, poet_sandbox_packs::apk::TOOLS);
    let mut command = Command::new("sh");
    command
        .args(["-c", SCRIPT, "poet-packs-apk"])
        .arg(&s.held)
        .arg("apk-tools=0-r0")
        .arg(pin("apk-tools-0-r0.apk"))
        .arg("--");
    for p in PACKAGES {
        let (name, version) = p.split_once('=').unwrap();
        command.arg(p).arg(pin(&format!("{name}-{version}.apk")));
    }
    command
        .args(extra)
        .current_dir(&s.pack)
        .env("PATH", path)
        .env("FAKE_PATH", std::env::var_os("PATH").unwrap())
        .env("FAKE_SERVED", &s.served);
    for (k, v) in env {
        command.env(k, v);
    }
    command.status().unwrap().code().unwrap_or(-1)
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
fn a_whole_install_leaves_the_root_and_nothing_of_the_boot() {
    let s = setup();
    assert_eq!(run(&s, None, &[], &[]), 0);
    assert_eq!(names(&s.pack), ["etc", "lib", "usr", "var"]);
    assert!(s.pack.join("usr/bin/sh").is_file());
}

#[test]
fn apk_installs_the_checked_files_alone_with_no_network() {
    let s = setup();
    assert_eq!(run(&s, None, &[], &[]), 0);
    let args = fs::read_to_string(s.served.join("apk-args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert!(args.contains(&"--no-network") && args.contains(&"--allow-untrusted"));
    assert!(!args
        .iter()
        .any(|a| a.starts_with("--repository") || a.starts_with("--keys-dir")));
    let files: Vec<&str> = args
        .iter()
        .filter(|a| a.ends_with(".apk"))
        .copied()
        .collect();
    assert_eq!(files.len(), 2);
    assert!(
        files[0].ends_with("/.poet-packs-boot/files/dash-1-r0.apk"),
        "{}",
        files[0]
    );
    assert!(
        files[1].ends_with("/.poet-packs-boot/files/bash-2-r1.apk"),
        "{}",
        files[1]
    );
}

#[test]
fn every_file_is_left_readable_and_every_folder_searchable_by_its_owner() {
    let s = setup();
    assert_eq!(run(&s, None, &[], &[]), 0);
    let mode = |p: &str| fs::metadata(s.pack.join(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("etc/shadow"), 0o400);
    assert_eq!(mode("var/empty"), 0o500);
    assert_eq!(fs::read(s.pack.join("etc/shadow")).unwrap(), b"secret\n");
}

#[test]
fn a_package_that_differs_from_its_pin_stops_before_apk_runs() {
    let s = setup();
    assert_eq!(run(&s, Some("bash-2-r1.apk"), &[], &[]), 1);
    assert!(!s.served.join("apk-args").exists(), "apk never ran");
    assert!(!s.pack.join("lib").exists());
}

#[test]
fn a_boot_file_that_differs_from_its_pin_stops_before_apk_runs() {
    let s = setup();
    assert_eq!(run(&s, Some("apk-tools-0-r0.apk"), &[], &[]), 1);
    assert!(!s.served.join("apk-args").exists());
    assert!(!s.pack.join("lib").exists());
}

#[test]
fn a_failing_fetch_fails_the_install() {
    let s = setup();
    fs::remove_file(s.served.join("dash-1-r0.apk")).unwrap();
    assert_ne!(run(&s, Some("dash-1-r0.apk"), &[], &[]), 0);
    assert!(!s.served.join("apk-args").exists());
}

#[test]
fn a_package_without_its_sha256_fails_the_install() {
    let s = setup();
    assert_eq!(run(&s, None, &["zlib=1-r0"], &[]), 1);
    assert!(!s.served.join("apk-args").exists());
}

#[test]
fn a_failing_apk_fails_with_its_code() {
    let s = setup();
    assert_eq!(run(&s, None, &[], &[("FAKE_APK_EXIT", "5")]), 5);
}

#[test]
fn held_files_are_installed_with_no_fetch() {
    let s = setup();
    hold_all(&s);
    assert_eq!(run(&s, None, &[], &[]), 0);
    assert!(!s.served.join("wget-calls").exists(), "wget never ran");
    assert!(s.pack.join("usr/bin/sh").is_file());
    let args = fs::read_to_string(s.served.join("apk-args")).unwrap();
    let files: Vec<&str> = args.lines().filter(|a| a.ends_with(".apk")).collect();
    let held = |file: &str| s.held.join(file).to_string_lossy().into_owned();
    assert_eq!(files, [held("dash-1-r0.apk"), held("bash-2-r1.apk")]);
    for file in FILES {
        assert!(
            s.held.join(file).is_file(),
            "{file} is left where it is held"
        );
    }
}

#[test]
fn a_file_that_is_not_held_is_fetched() {
    let s = setup();
    fs::rename(s.served.join("dash-1-r0.apk"), s.held.join("dash-1-r0.apk")).unwrap();
    assert_eq!(run(&s, None, &[], &[]), 0);
    let calls = fs::read_to_string(s.served.join("wget-calls")).unwrap();
    assert_eq!(
        calls.lines().collect::<Vec<_>>(),
        ["apk-tools-0-r0.apk", "bash-2-r1.apk"]
    );
}

#[test]
fn a_held_file_that_differs_from_its_pin_stops_before_apk_with_no_fetch() {
    let s = setup();
    fs::write(s.held.join("bash-2-r1.apk"), "bash=2-r2").unwrap();
    // Pinned from the served file, which is the right one: the held one differs from it.
    let pin = sha256(&s.bin, &s.served.join("bash-2-r1.apk"));
    let path = poet_sandbox_packs::testkit::tools_path(&s.bin, poet_sandbox_packs::apk::TOOLS);
    let mut command = Command::new("sh");
    command
        .args(["-c", SCRIPT, "poet-packs-apk"])
        .arg(&s.held)
        .arg("apk-tools=0-r0")
        .arg(sha256(&s.bin, &s.served.join("apk-tools-0-r0.apk")))
        .arg("--")
        .arg("dash=1-r0")
        .arg(sha256(&s.bin, &s.served.join("dash-1-r0.apk")))
        .arg("bash=2-r1")
        .arg(pin)
        .current_dir(&s.pack)
        .env("PATH", path)
        .env("FAKE_PATH", std::env::var_os("PATH").unwrap())
        .env("FAKE_SERVED", &s.served);
    assert_eq!(command.status().unwrap().code(), Some(1));
    assert!(!s.served.join("apk-args").exists(), "apk never ran");
    let calls = fs::read_to_string(s.served.join("wget-calls")).unwrap();
    assert!(
        !calls.contains("bash"),
        "the held file is not fetched again"
    );
}

#[test]
fn a_package_beyond_the_pinned_set_fails_the_install() {
    let s = setup();
    assert_eq!(run(&s, None, &[], &[("FAKE_APK_EXTRA", "extra=9-r9")]), 1);
}

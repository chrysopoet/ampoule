//! The Rust script, run on this machine against stand-ins: `wget` serves files from a folder, and
//! the served `rustup-init` writes the folders the real one makes. Unix only: the script is a
//! POSIX shell script for the install world. The script runs with its `TOOLS` alone on its `PATH`.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use poet_sandbox_packs::rust::{RUSTUP_SHA256, RUSTUP_VERSION, SCRIPT};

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

/// A stand-in `rustup-init`: makes the toolchain's folder under `$RUSTUP_HOME` and `cargo/bin`.
const FAKE_RUSTUP_INIT: &str = r#"#!/bin/sh
PATH=$FAKE_PATH
mkdir -p "$RUSTUP_HOME/toolchains/x/bin" "$CARGO_HOME/bin"
echo "$*" > "$RUSTUP_HOME/args"
"#;

struct Setup {
    _dir: tempfile::TempDir,
    bin: PathBuf,
    served: PathBuf,
    pack: PathBuf,
    fake_sum: String,
}

fn write_program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A served stand-in `rustup-init`, and the SHA-256 of that stand-in.
fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    let served = dir.path().join("served");
    let pack = dir.path().join("pack");
    for d in [&bin, &served, &pack] {
        fs::create_dir_all(d).unwrap();
    }
    write_program(&bin.join("wget"), FAKE_WGET);
    write_program(&bin.join("sha256sum"), FAKE_SHA256SUM);
    fs::write(served.join("rustup-init"), FAKE_RUSTUP_INIT).unwrap();
    let out = Command::new(bin.join("sha256sum"))
        .arg(served.join("rustup-init"))
        .output()
        .unwrap();
    let fake_sum = String::from_utf8(out.stdout).unwrap()[..64].to_string();
    Setup {
        _dir: dir,
        bin,
        served,
        pack,
        fake_sum,
    }
}

/// Runs the script on a machine whose `uname -m` is `arch`. The stand-in cannot have the real
/// release's checksum, so the script runs with each pinned checksum swapped for the stand-in's.
fn run(s: &Setup, arch: &str) -> i32 {
    write_program(&s.bin.join("uname"), &format!("#!/bin/sh\necho {arch}\n"));
    let script = RUSTUP_SHA256
        .iter()
        .fold(SCRIPT.to_string(), |script, (_, sum)| {
            script.replace(sum, &s.fake_sum)
        });
    let path = poet_sandbox_packs::testkit::tools_path(&s.bin, poet_sandbox_packs::rust::TOOLS);
    Command::new("sh")
        .args(["-c", &script, "poet-packs-rust", "1.101.0"])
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
fn the_pack_is_rustup_and_cargo_with_nothing_of_the_download() {
    let s = setup();
    assert_eq!(run(&s, "aarch64"), 0);
    assert_eq!(names(&s.pack), ["cargo", "rustup"]);
    let args = fs::read_to_string(s.pack.join("rustup/args")).unwrap();
    assert!(args.contains("--default-toolchain 1.101.0"), "{args}");
    assert!(args.contains("--profile minimal"), "{args}");
    assert!(args.contains("--component rustfmt,clippy"), "{args}");
}

/// The bug this pins: the script took the latest `rustup-init`, which is part of the pack, so a
/// rustup release changed the digest of every Rust pack and no locked pack could be built again.
#[test]
fn rustup_init_is_fetched_from_its_pinned_release_only() {
    let s = setup();
    assert_eq!(run(&s, "aarch64"), 0);
    let urls = fs::read_to_string(s.served.join("urls")).unwrap();
    assert_eq!(
        urls,
        format!(
            "https://static.rust-lang.org/rustup/archive/{RUSTUP_VERSION}/aarch64-unknown-linux-gnu/rustup-init\n"
        )
    );
}

#[test]
fn each_architecture_has_its_own_pinned_checksum() {
    for (arch, sum) in RUSTUP_SHA256 {
        assert_eq!(sum.len(), 64, "{arch}");
        assert!(SCRIPT.contains(&format!("{arch}) sum={sum}")), "{arch}");
    }
    let arches: Vec<&str> = RUSTUP_SHA256.iter().map(|(arch, _)| *arch).collect();
    assert_eq!(arches, ["aarch64", "x86_64"]);
}

#[test]
fn a_rustup_init_that_differs_from_its_pinned_checksum_is_not_run() {
    let s = setup();
    fs::write(s.served.join("rustup-init"), "#!/bin/sh\nexit 0\n").unwrap();
    assert_eq!(run(&s, "aarch64"), 1);
    assert!(!s.pack.join("rustup").exists());
}

#[test]
fn an_architecture_with_no_pinned_checksum_is_not_run() {
    let s = setup();
    assert_eq!(run(&s, "riscv64"), 1);
    assert!(!s.pack.join("rustup").exists());
}

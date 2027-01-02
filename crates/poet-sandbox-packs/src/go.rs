//! The Go installer of potion (ADR 7f78, in the repository's `docs/adr/`): the Go project's
//! official Linux build, from `dl.google.com`, planned for one exact version.

pub use crate::core::Plan;
use crate::core::{exact_version, Installer, Kind, PlanError};

/// The host the plan may reach: the Go project's downloads, which serve each release's archives
/// and a `.sha256` file beside each. `go.dev/dl/` sends its links there.
pub const HOST: &str = "dl.google.com";

/// The script the world runs, in the empty folder that becomes the pack. `$1` is the version. It
/// fetches the archive for the guest's architecture and its `.sha256`, checks the archive before
/// unpacking it, and keeps its one top folder, `go`, so `go/bin/go` is in the pack, as Go's own
/// instructions install it under `/usr/local`. The version is an argument, never spliced into the
/// script.
///
/// It runs only the shell's own commands and [`TOOLS`].
pub const SCRIPT: &str = r#"set -eu
v="$1"
case "$(uname -m)" in
    aarch64) a=arm64 ;;
    x86_64) a=amd64 ;;
    *) echo "the Go project has no build for $(uname -m)" >&2; exit 1 ;;
esac
name="go$v.linux-$a.tar.gz"
base="https://dl.google.com/go"
dl="$PWD/.poet-packs-download"
rm -rf "$dl"
mkdir -p "$dl/unpack"
wget -q -O "$dl/$name" "$base/$name"
wget -q -O "$dl/$name.sha256" "$base/$name.sha256"
want=$(tr -d ' \n' < "$dl/$name.sha256")
got=$(sha256sum "$dl/$name" | cut -d' ' -f1)
[ -n "$want" ] && [ "$want" = "$got" ] || { echo "$name differs from its .sha256" >&2; exit 1; }
tar --no-same-owner -xzf "$dl/$name" -C "$dl/unpack"
[ "$(ls -A "$dl/unpack")" = go ] || { echo "$name holds more than its go folder" >&2; exit 1; }
mv "$dl/unpack/go" "$PWD/go"
rm -rf "$dl"
"#;

/// The commands [`SCRIPT`] runs besides the shell's own, which the install world's root must give.
/// potion's userland gives each (`potion_apk::COMMANDS`), and the script's tests run it with these
/// alone on its `PATH`.
pub const TOOLS: &[&str] = &[
    "uname",
    "rm",
    "mkdir",
    "wget",
    "tr",
    "sha256sum",
    "cut",
    "tar",
    "gzip",
    "ls",
    "mv",
];

/// The installer of Go. It has no state and no table of versions.
#[derive(Debug, Clone, Copy, Default)]
pub struct GoInstaller;

impl Installer for GoInstaller {
    fn kind(&self) -> Kind {
        Kind::Go
    }

    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        let version = exact_version(version).ok_or(PlanError::BadVersion)?;
        if !matches!(arch, "aarch64" | "x86_64") {
            return Err(PlanError::UnsupportedArch);
        }
        Ok(Plan {
            kind: Kind::Go,
            version: version.clone(),
            arch: arch.to_string(),
            program: vec![
                "sh".to_string(),
                "-c".to_string(),
                SCRIPT.to_string(),
                "poet-packs-go".to_string(),
                version,
            ],
            hosts: vec![HOST.to_string()],
        })
    }
}

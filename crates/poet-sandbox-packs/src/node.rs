//! The Node installer of potion (ADR c3wr, in the repository's `docs/adr/`): the Node project's
//! official Linux build, from `nodejs.org`, planned for one exact version.

pub use crate::core::Plan;
use crate::core::{exact_version, Installer, Kind, PlanError};

/// The host the plan may reach: the Node project's distribution, which serves each release's
/// archives and their `SHASUMS256.txt`.
pub const HOST: &str = "nodejs.org";

/// The script the world runs, in the empty folder that becomes the pack. `$1` is the version. It
/// fetches the archive for the guest's architecture and `SHASUMS256.txt`, checks the archive
/// before unpacking it, and moves the contents of its top folder to the pack's root, so
/// `bin/node` is there. The version is an argument, never spliced into the script.
///
/// It runs only the shell's own commands and [`TOOLS`].
pub const SCRIPT: &str = r#"set -eu
v="$1"
case "$(uname -m)" in
    aarch64) a=arm64 ;;
    x86_64) a=x64 ;;
    *) echo "the Node project has no build for $(uname -m)" >&2; exit 1 ;;
esac
name="node-v$v-linux-$a"
base="https://nodejs.org/dist/v$v"
dl="$PWD/.poet-packs-download"
rm -rf "$dl"
mkdir -p "$dl/unpack"
wget -q -O "$dl/$name.tar.gz" "$base/$name.tar.gz"
wget -q -O "$dl/SHASUMS256.txt" "$base/SHASUMS256.txt"
want=$(awk -v f="$name.tar.gz" '$2 == f { print $1 }' "$dl/SHASUMS256.txt")
got=$(sha256sum "$dl/$name.tar.gz" | cut -d' ' -f1)
[ -n "$want" ] && [ "$want" = "$got" ] || { echo "$name.tar.gz differs from SHASUMS256.txt" >&2; exit 1; }
tar --no-same-owner -xzf "$dl/$name.tar.gz" -C "$dl/unpack"
for f in "$dl/unpack/$name"/*; do mv "$f" "$PWD/"; done
rmdir "$dl/unpack/$name" "$dl/unpack" 2>/dev/null || { echo "$name holds a file the install did not move" >&2; exit 1; }
rm -f "$dl/$name.tar.gz" "$dl/SHASUMS256.txt"
rmdir "$dl"
"#;

/// The commands [`SCRIPT`] runs besides the shell's own, which the install world's root must give.
/// potion's userland gives each (`potion_apk::COMMANDS`), and the script's tests run it with these
/// alone on its `PATH`.
pub const TOOLS: &[&str] = &[
    "uname",
    "rm",
    "mkdir",
    "wget",
    "awk",
    "sha256sum",
    "cut",
    "tar",
    "gzip",
    "mv",
    "rmdir",
];

/// The installer of Node. It has no state and no table of versions.
#[derive(Debug, Clone, Copy, Default)]
pub struct NodeInstaller;

impl Installer for NodeInstaller {
    fn kind(&self) -> Kind {
        Kind::Node
    }

    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        let version = exact_version(version).ok_or(PlanError::BadVersion)?;
        if !matches!(arch, "aarch64" | "x86_64") {
            return Err(PlanError::UnsupportedArch);
        }
        Ok(Plan {
            kind: Kind::Node,
            version: version.clone(),
            arch: arch.to_string(),
            program: vec![
                "sh".to_string(),
                "-c".to_string(),
                SCRIPT.to_string(),
                "poet-packs-node".to_string(),
                version,
            ],
            hosts: vec![HOST.to_string()],
        })
    }
}

//! The Python installer of potion (ADR w5p3, in the repository's `docs/adr/`): CPython as
//! python-build-standalone builds it for Linux, the build of the first release that holds the
//! exact version, found by the project's tags and checked against that release's `SHA256SUMS`.

pub use crate::core::Plan;
use crate::core::{exact_version, Installer, Kind, PlanError};

/// The hosts the plan may reach: GitHub, which serves the project's tags and its releases, and the
/// host its release downloads are sent on to.
pub const HOSTS: [&str; 2] = ["github.com", "release-assets.githubusercontent.com"];

/// The script the world runs, in the empty folder that becomes the pack. `$1` is the version. It
/// lists the project's release tags (the git refs GitHub serves, so no rate-limited API), walks
/// them from the newest, and takes the oldest release whose `SHA256SUMS` names the version's
/// archive, so the same version gives the same archive whenever it is installed. Their
/// `SHA256SUMS` are fetched five at a time and read in tag order. It stops when a release's
/// newest patch of the version's minor is lower than the version. It fails on any fetch that
/// fails in a release the walk reaches. It checks the archive before unpacking it, and the pack
/// is the archive's one top folder, `python`. The version is an argument, never spliced in.
///
/// It runs only the shell's own commands and [`TOOLS`].
pub const SCRIPT: &str = r#"set -eu
v="$1"
machine=$(uname -m)
case "$machine" in
    aarch64|x86_64) t="$machine-unknown-linux-gnu" ;;
    *) echo "python-build-standalone has no build for $machine" >&2; exit 1 ;;
esac
repo="https://github.com/astral-sh/python-build-standalone"
minor="${v%.*}"
patch="${v##*.}"
dl="$PWD/.poet-packs-download"
rm -rf "$dl"
mkdir -p "$dl/unpack"
wget -q -O "$dl/refs" "$repo.git/info/refs?service=git-upload-pack"
tr '\000' '\n' < "$dl/refs" | sed -n 's|^[0-9a-f]* refs/tags/\([0-9]\{8\}\)$|\1|p' | sort -r > "$dl/tags"
tag=""
want=""
stop=0
# Read the sorted tags once. Keep up to five (tag, pid) pairs in order.
# A later download can still be running while we check an earlier one.
trap 'wait' EXIT
while [ "$stop" -eq 0 ]; do
    set --
    i=0
    while [ "$i" -lt 5 ] && IFS= read -r r; do
        wget -q -O "$dl/sums.$i" "$repo/releases/download/$r/SHA256SUMS" </dev/null &
        set -- "$@" "$r" "$!"
        i=$((i + 1))
    done
    [ "$#" -gt 0 ] || break
    i=0
    while [ "$#" -gt 0 ]; do
        r="$1"
        wait "$2" || { echo "release $r has no SHA256SUMS" >&2; exit 1; }
        shift 2
        s=$(awk -v f="cpython-$v+$r-$t-install_only_stripped.tar.gz" '$2 == f { print $1 }' "$dl/sums.$i")
        if [ -n "$s" ]; then tag="$r"; want="$s"; i=$((i + 1)); continue; fi
        [ -z "$tag" ] || { stop=1; break; }
        p=$(awk -v m="cpython-$minor." -v e="+$r-$t-install_only_stripped.tar.gz" '
            index($2, m) == 1 && substr($2, length($2) - length(e) + 1) == e {
                x = substr($2, length(m) + 1, length($2) - length(m) - length(e))
                if (x ~ /^[0-9]+$/ && (best == "" || x + 0 > best + 0)) best = x
            }
            END { print best }' "$dl/sums.$i")
        if [ -n "$p" ] && [ "$p" -lt "$patch" ]; then stop=1; break; fi
        i=$((i + 1))
    done
done < "$dl/tags"
[ -n "$tag" ] || { echo "python-build-standalone has no build of CPython $v for $t" >&2; exit 1; }
name="cpython-$v+$tag-$t-install_only_stripped.tar.gz"
wget -q -O "$dl/$name" "$repo/releases/download/$tag/$name"
got=$(sha256sum "$dl/$name")
got=${got%% *}
[ "$want" = "$got" ] || { echo "$name differs from SHA256SUMS" >&2; exit 1; }
tar --no-same-owner -xzf "$dl/$name" -C "$dl/unpack"
[ "$(ls -A "$dl/unpack")" = python ] || { echo "$name holds more than its python folder" >&2; exit 1; }
mv "$dl/unpack/python" "$PWD/python"
# Reap any speculative fetches before removing their output directory.
wait
trap - EXIT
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
    "sed",
    "sort",
    "awk",
    "sha256sum",
    "tar",
    "gzip",
    "ls",
    "mv",
];

/// The installer of Python. It has no state and no table of versions.
#[derive(Debug, Clone, Copy, Default)]
pub struct PythonInstaller;

impl Installer for PythonInstaller {
    fn kind(&self) -> Kind {
        Kind::Python
    }

    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        let version = exact_version(version).ok_or(PlanError::BadVersion)?;
        if !matches!(arch, "aarch64" | "x86_64") {
            return Err(PlanError::UnsupportedArch);
        }
        Ok(Plan {
            kind: Kind::Python,
            version: version.clone(),
            arch: arch.to_string(),
            program: vec![
                "sh".to_string(),
                "-c".to_string(),
                SCRIPT.to_string(),
                "poet-packs-python".to_string(),
                version,
            ],
            hosts: HOSTS.iter().map(|h| h.to_string()).collect(),
        })
    }

    /// The build holds terminfo entries whose names differ only in case (`E/Eterm` and
    /// `e/eterm`), so its folder must tell them apart.
    fn needs_case(&self) -> bool {
        true
    }
}

//! The userland installer of potion (ADR n5rb, in the repository's `docs/adr/`): Wolfi's
//! `apk` installs a pinned set of packages, a shell, coreutils, git and a C compiler and linker with
//! what they need, into an empty root, in a world that reaches Wolfi's repository alone.
//!
//! Every file the plan fetches is pinned by its SHA-256, for each architecture: `apk` itself and
//! the libraries it needs (the guest has no `apk`), and every package of the set. The plan checks
//! each file before `apk` runs, and `apk` installs those files alone, with no network, so what is
//! installed rests on the pins and on no signature. After the install, the set `apk` installed
//! must be exactly the pinned one.
//!
//! The set holds every command a plan runs ([`COMMANDS`]), so a world rooted in it runs every
//! plan, its own included. A machine with no userland yet roots its first install in
//! [`bootstrap`]'s image of the set, made on the host, which also holds the package files it
//! fetched, in [`HELD`], so that install fetches nothing a second time.

pub use crate::core::Plan;
use crate::core::{exact_version, Installer, Kind, PlanError};

pub mod bootstrap;

#[rustfmt::skip]
mod pins;
pub use pins::{ASKED, BOOT, KEY_SHA256, PACKAGES, VERSION};

/// The host the plan may reach: Wolfi's package repository.
pub const HOST: &str = "packages.wolfi.dev";

/// Wolfi's repository, as `apk` names it. The script holds the same text.
pub const REPOSITORY: &str = "https://packages.wolfi.dev/os";

/// The folder of the install world's root where [`SCRIPT`] looks for each file before it fetches
/// it, as `NAME-VERSION.apk`. [`bootstrap::write_image`] keeps there every package file it
/// fetched, so a first install roots in an image that holds the files it needs. A userland pack
/// holds no such folder, so an install rooted in one fetches.
pub const HELD: &str = "/var/cache/poet-packs-apk";

/// A package at its pinned version, with the SHA-256 of its file, `name-version.apk`, for each
/// architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Package {
    /// The package's name in the repository.
    pub name: &'static str,
    /// Its version, as `apk` writes it (`5.3-r15`).
    pub version: &'static str,
    /// The SHA-256 of its file for `aarch64`.
    pub aarch64: &'static str,
    /// The SHA-256 of its file for `x86_64`.
    pub x86_64: &'static str,
}

impl Package {
    /// The SHA-256 of its file for `arch`, or `None` for an architecture the set is not pinned for.
    pub fn sha256(&self, arch: &str) -> Option<&'static str> {
        match arch {
            "aarch64" => Some(self.aarch64),
            "x86_64" => Some(self.x86_64),
            _ => None,
        }
    }
}

/// The script the world runs, in the empty folder that becomes the pack. Its arguments are the
/// folder of held files ([`HELD`]), then each boot file as `name=version` and its SHA-256, then
/// `--`, then each package the same way. Nothing it installs is spliced into its text. It takes
/// each file from the held folder when the root holds it there, and fetches it otherwise; either
/// way it checks every file against its pin before `apk` runs, and a held file that differs stops
/// the install, with no fetch in its place. `apk` installs the checked files alone, with no
/// network and no index. At the end it makes every
/// file readable and every folder searchable by its owner, so the store can read the pack on a
/// host where the user is not root (`/etc/shadow` is mode 000 in Wolfi's layout).
///
/// It runs only the shell's own commands, [`TOOLS`] and the `apk` it unpacks.
pub const SCRIPT: &str = r#"set -eu
repo=https://packages.wolfi.dev/os
arch=$(uname -m)
held=$1
shift
boot="$PWD/.poet-packs-boot"
rm -rf "$boot"
mkdir -p "$boot/root" "$boot/files"
fetch() {
    file="${1%%=*}-${1#*=}.apk"
    if [ -f "$held/$file" ]; then
        path="$held/$file"
    else
        path="$boot/files/$file"
        wget -q -O "$path" "$repo/$arch/$file"
    fi
    [ "$(sha256sum "$path" | cut -d' ' -f1)" = "$2" ] || { echo "$file differs from its pin" >&2; exit 1; }
}
while [ "$1" != "--" ]; do
    fetch "$1" "$2"
    tar --no-same-owner -xzf "$path" -C "$boot/root"
    rm -f "$boot/files/$file"
    shift 2
done
shift
[ $(($# % 2)) -eq 0 ] || { echo "a package has no SHA-256" >&2; exit 1; }
n=$(($# / 2))
while [ "$n" -gt 0 ]; do
    p="$1"
    fetch "$1" "$2"
    shift 2
    printf '%s\n' "$p" >> "$boot/want"
    set -- "$@" "$path"
    n=$((n - 1))
done
LD_LIBRARY_PATH="$boot/root/usr/lib" "$boot/root/usr/bin/apk" add --root "$PWD" --initdb --no-cache --no-scripts \
    --no-network --allow-untrusted "$@" >&2
sort "$boot/want" > "$boot/want.sorted"
awk '/^P:/{p=substr($0,3)} /^V:/{print p"="substr($0,3)}' "$PWD/lib/apk/db/installed" | sort > "$boot/got"
if ! cmp -s "$boot/want.sorted" "$boot/got"; then
    echo "apk installed another set of packages than the pinned one" >&2
    rm -rf "$boot"
    exit 1
fi
rm -rf "$boot"
find "$PWD" -type d ! -perm -0500 -exec chmod u+rx {} \;
find "$PWD" ! -type l ! -perm -0400 -exec chmod u+r {} +
"#;

/// The commands [`SCRIPT`] runs besides the shell's own, which the install world's root must give.
/// The set gives each ([`COMMANDS`]), and the script's tests run it with these alone on its `PATH`.
pub const TOOLS: &[&str] = &[
    "uname",
    "rm",
    "mkdir",
    "wget",
    "sha256sum",
    "cut",
    "tar",
    "gzip",
    "sort",
    "awk",
    "cmp",
    "find",
    "chmod",
];

/// The commands the userland gives in `usr/bin` that potion's install plans may run: each one a
/// plan's `TOOLS` names, with `sh`. A test of the consumer checks that every plan's `TOOLS` are
/// here, and a test with the network that each is in the set's files.
pub const COMMANDS: &[&str] = &[
    "awk",
    "chmod",
    "cmp",
    "cut",
    "find",
    "gzip",
    "ls",
    "mkdir",
    "mv",
    "rm",
    "rmdir",
    "sed",
    "sh",
    "sha256sum",
    "sort",
    "tar",
    "tr",
    "uname",
    "wget",
];

/// The installer of the userland. It has no state: the set it installs is [`PACKAGES`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ApkInstaller;

impl Installer for ApkInstaller {
    fn kind(&self) -> Kind {
        Kind::Userland
    }

    /// `linux-headers` holds names that differ only in case, such as `xt_MARK.h` and `xt_mark.h`
    /// (ADR n5rb).
    fn needs_case(&self) -> bool {
        true
    }

    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        let version = exact_version(version).ok_or(PlanError::BadVersion)?;
        if BOOT[0].sha256(arch).is_none() {
            return Err(PlanError::UnsupportedArch);
        }
        if version != VERSION {
            return Err(PlanError::UnknownVersion);
        }
        let mut program = vec![
            "sh".to_string(),
            "-c".to_string(),
            SCRIPT.to_string(),
            "poet-packs-apk".to_string(),
            HELD.to_string(),
        ];
        let pinned = |p: &Package| {
            [
                format!("{}={}", p.name, p.version),
                p.sha256(arch).unwrap_or_default().to_string(),
            ]
        };
        program.extend(BOOT.iter().flat_map(pinned));
        program.push("--".to_string());
        program.extend(PACKAGES.iter().flat_map(pinned));
        Ok(Plan {
            kind: Kind::Userland,
            version,
            arch: arch.to_string(),
            program,
            hosts: vec![HOST.to_string()],
        })
    }
}

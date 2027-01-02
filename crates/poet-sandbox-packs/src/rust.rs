//! The Rust installer of potion (ADR f4mr, in the repository's `docs/adr/`): the official
//! `rustup-init`, from the Rust distribution host, planned for one exact version.

pub use crate::core::Plan;
use crate::core::{exact_version, Installer, Kind, PlanError};

/// The host the plan may reach: the Rust distribution, which serves `rustup-init`.
pub const HOST: &str = "static.rust-lang.org";

/// The release of `rustup-init` the script fetches. `rustup` installs itself into the pack, so its
/// release is part of the pack's digest: the latest one would change the digest of every Rust pack
/// at each rustup release, and no locked pack could be built again.
pub const RUSTUP_VERSION: &str = "1.29.3";

/// The SHA-256 of [`RUSTUP_VERSION`]'s `rustup-init`, per architecture, as the Rust distribution
/// published them. The script runs only a file that matches its architecture's checksum.
pub const RUSTUP_SHA256: &[(&str, &str)] = &[
    (
        "aarch64",
        "9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282",
    ),
    (
        "x86_64",
        "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55",
    ),
];

/// The script the world runs. `$1` is the version. It fetches [`RUSTUP_VERSION`]'s `rustup-init`
/// for the machine's architecture, checks it against [`RUSTUP_SHA256`], and runs it into the folder
/// the world starts in, so the toolchain lands in `rustup` and `cargo` there. The version is an
/// argument, never spliced into the script.
///
/// It runs only the shell's own commands, [`TOOLS`] and `rustup-init`.
pub const SCRIPT: &str = r#"set -eu
v="$1"
arch="$(uname -m)"
case "$arch" in
aarch64) sum=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282 ;;
x86_64) sum=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55 ;;
*) echo "no pinned rustup-init for $arch" >&2; exit 1 ;;
esac
wget -q -O rustup-init "https://static.rust-lang.org/rustup/archive/1.29.3/$arch-unknown-linux-gnu/rustup-init"
[ "$sum" = "$(sha256sum rustup-init | cut -d' ' -f1)" ] || { echo "rustup-init checksum differs" >&2; exit 1; }
chmod +x rustup-init
RUSTUP_HOME="$PWD/rustup" CARGO_HOME="$PWD/cargo" ./rustup-init -y --profile minimal --component rustfmt,clippy --default-toolchain "$v" --no-modify-path >&2
rm -f rustup-init
"#;

/// The commands [`SCRIPT`] runs besides the shell's own, which the install world's root must give.
/// potion's userland gives each (`potion_apk::COMMANDS`), and the script's tests run it with these
/// alone on its `PATH`.
pub const TOOLS: &[&str] = &["uname", "wget", "cut", "sha256sum", "chmod", "rm"];

/// The installer of Rust. It has no state and no table of versions.
#[derive(Debug, Clone, Copy, Default)]
pub struct RustInstaller;

impl Installer for RustInstaller {
    fn kind(&self) -> Kind {
        Kind::Rust
    }

    fn plan(&self, version: &str, arch: &str) -> Result<Plan, PlanError> {
        let version = exact_version(version).ok_or(PlanError::BadVersion)?;
        if !matches!(arch, "aarch64" | "x86_64") {
            return Err(PlanError::UnsupportedArch);
        }
        Ok(Plan {
            kind: Kind::Rust,
            version: version.clone(),
            arch: arch.to_string(),
            program: vec![
                "sh".to_string(),
                "-c".to_string(),
                SCRIPT.to_string(),
                "poet-packs-rust".to_string(),
                version,
            ],
            hosts: vec![HOST.to_string()],
        })
    }
}

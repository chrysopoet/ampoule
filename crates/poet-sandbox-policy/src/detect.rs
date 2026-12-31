//! The toolchains a project uses, as `poet-sandbox-packs` reads them from the project's own files:
//! `rust`, `node`, `go` and `python`, each with the file that showed it and its version. The version
//! is the project's exact pin, which the pack installer builds whatever it is, else `poet-sandbox`'s
//! default for the kind ([`DEFAULT_VERSIONS`]). A Rust project also brings the `userland`, whose C
//! compiler Rust calls as `cc` to link on Linux.

#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

use poet_sandbox::{Error, PolicyProblem};
use poet_sandbox_packs::{Kind, PackRef};

use crate::PolicyFile;

/// The version a policy names for a kind when the project pins none: an exact version the pack
/// installer builds. They are the versions this build's tests and measurements ran.
pub const DEFAULT_VERSIONS: &[(Kind, &str)] = &[
    (Kind::Rust, "1.100.1"),
    (Kind::Node, "26.14.0"),
    (Kind::Go, "1.27.4"),
    (Kind::Python, "3.13.18"),
    (Kind::Userland, poet_sandbox_packs::USERLAND_VERSION),
];

/// The default version of `kind`.
pub fn default_version(kind: Kind) -> &'static str {
    DEFAULT_VERSIONS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, v)| *v)
        .expect("every kind has a default version")
}

/// One toolchain a project uses, as a policy's `toolchains` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// The kind, as `poet-sandbox-packs` names it.
    pub tool: String,
    /// The version the policy names: the project's exact pin, or the default.
    pub version: String,
    /// The marker file that showed the tool, relative to the project's folder.
    pub file: String,
    /// Whether the version is the project's own pin, not the default.
    pub pinned: bool,
}

impl Detected {
    /// The pack as a policy names it: `KIND@VERSION`.
    pub fn reference(&self) -> String {
        format!("{}@{}", self.tool, self.version)
    }
}

/// The toolchains the project at `folder` uses, in the order rust (with the userland), node, go,
/// python. A pin `poet-sandbox-packs` could not read (a broken or unreadable file), a range or a
/// channel counts as no pin.
pub fn detect(folder: &Path) -> Vec<Detected> {
    let mut found = Vec::new();
    for need in poet_sandbox_packs::needs(&poet_sandbox_packs::fs::Folder::new(folder)) {
        let (version, pinned) = match need.pin.exact() {
            Some(pin) => (pin.to_string(), true),
            None => (default_version(need.kind).to_string(), false),
        };
        found.push(Detected {
            tool: need.kind.name().to_string(),
            version,
            file: need.file.clone(),
            pinned,
        });
        if need.kind == Kind::Rust {
            found.push(Detected {
                tool: Kind::Userland.name().to_string(),
                version: default_version(Kind::Userland).to_string(),
                file: need.file,
                pinned: false,
            });
        }
    }
    found
}

/// The toolchains used across `folders`, checked in priority order and merged by tool kind so the
/// first folder declaring a toolchain wins (for example, a subdirectory's `rust-toolchain.toml` or
/// `Cargo.toml` before the repository root). Duplicate folders are scanned once.
pub fn detect_in_dirs(folders: &[&Path]) -> Vec<Detected> {
    let mut seen_dirs: Vec<PathBuf> = Vec::with_capacity(folders.len());
    let mut found: Vec<Detected> = Vec::new();
    for &folder in folders {
        let key = folder.to_path_buf();
        if seen_dirs.contains(&key) {
            continue;
        }
        seen_dirs.push(key);
        for item in detect(folder) {
            if !found.iter().any(|existing| existing.tool == item.tool) {
                found.push(item);
            }
        }
    }
    found
}

fn kind_by_name(name: &str) -> Option<Kind> {
    Kind::ALL.into_iter().find(|k| k.name() == name)
}

/// Ensures every toolchain in `extra` is present in `file.toolchains` (and recorded in `detected`).
///
/// Each entry is either:
/// - a bare kind name (`rust`, `node`, `go`, `python`, `userland`), which adds that kind at its
///   [`default_version`] only when `file.toolchains` does not already include that kind, or
/// - an exact pack reference `KIND@VERSION`, which replaces any existing entry for that kind.
///
/// Adding `rust` also ensures `userland` (at its default version) is present so Rust can link.
pub fn ensure_toolchains(
    file: &mut PolicyFile,
    detected: &mut Vec<Detected>,
    extra: &[String],
) -> Result<(), Error> {
    for raw in extra {
        let spec = raw.trim();
        let (kind, version, explicit_pin) = if spec.contains('@') {
            let parsed = PackRef::parse(spec)
                .map_err(|_| Error::PolicyInvalid(PolicyProblem::BadToolchain(raw.clone())))?;
            (parsed.kind, parsed.version, true)
        } else if let Some(kind) = kind_by_name(spec) {
            (kind, default_version(kind).to_string(), false)
        } else {
            return Err(Error::PolicyInvalid(PolicyProblem::BadToolchain(
                raw.clone(),
            )));
        };
        add_or_replace_toolchain(file, detected, kind, version, explicit_pin);
        if kind == Kind::Rust {
            add_or_replace_toolchain(
                file,
                detected,
                Kind::Userland,
                default_version(Kind::Userland).to_string(),
                false,
            );
        }
    }
    Ok(())
}

fn add_or_replace_toolchain(
    file: &mut PolicyFile,
    detected: &mut Vec<Detected>,
    kind: Kind,
    version: String,
    replace_existing: bool,
) {
    let prefix = format!("{}@", kind.name());
    let reference = format!("{prefix}{version}");
    if let Some(pos) = file.toolchains.iter().position(|t| t.starts_with(&prefix)) {
        if !replace_existing {
            return;
        }
        file.toolchains[pos] = reference;
        if let Some(entry) = detected.iter_mut().find(|d| d.tool == kind.name()) {
            entry.version = version;
            entry.pinned = true;
        } else {
            detected.push(Detected {
                tool: kind.name().to_string(),
                version,
                file: "cli".to_string(),
                pinned: true,
            });
        }
        return;
    }
    file.toolchains.push(reference);
    detected.push(Detected {
        tool: kind.name().to_string(),
        version,
        file: "cli".to_string(),
        pinned: replace_existing,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    fn refs(found: &[Detected]) -> Vec<String> {
        found.iter().map(Detected::reference).collect()
    }

    fn userland() -> String {
        format!("userland@{}", poet_sandbox_packs::USERLAND_VERSION)
    }

    #[test]
    fn each_marker_file_names_its_kind_at_the_default_version() {
        let dir = project(&[
            ("Cargo.toml", "[package]\n"),
            ("package.json", "{}"),
            ("go.mod", "module x\n"),
        ]);
        let found = detect(dir.path());
        assert_eq!(
            refs(&found),
            ["rust@1.100.1", &userland(), "node@26.14.0", "go@1.27.4"]
        );
        assert_eq!(found[0].file, "Cargo.toml");
        assert_eq!(
            found[1].file, "Cargo.toml",
            "the userland is shown by rust's file"
        );
        assert!(found.iter().all(|d| !d.pinned));
    }

    #[test]
    fn nothing_is_detected_without_a_marker() {
        let dir = project(&[("README.md", "")]);
        assert!(detect(dir.path()).is_empty());
    }

    #[test]
    fn any_exact_pin_is_the_version() {
        let dir = project(&[(
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.101.0\"\n",
        )]);
        let found = detect(dir.path());
        assert_eq!(refs(&found), ["rust@1.101.0", &userland()]);
        assert!(found[0].pinned);
        let dir = project(&[("go.mod", "module x\n\ngo 1.26.0\ntoolchain go1.99.0\n")]);
        assert_eq!(refs(&detect(dir.path())), ["go@1.99.0"]);
        let dir = project(&[(".python-version", "3.12.4\n")]);
        assert_eq!(refs(&detect(dir.path())), ["python@3.12.4"]);
    }

    #[test]
    fn a_range_or_a_channel_is_no_pin() {
        let dir = project(&[
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n"),
            ("package.json", r#"{"engines": {"node": ">=20"}}"#),
            ("go.mod", "module x\ngo 1.27\n"),
        ]);
        let found = detect(dir.path());
        assert_eq!(
            refs(&found),
            ["rust@1.100.1", &userland(), "node@26.14.0", "go@1.27.4"]
        );
        assert!(found.iter().all(|d| !d.pinned));
        let dir = project(&[("package.json", r#"{"engines": {"node": "v26.14.0"}}"#)]);
        assert_eq!(refs(&detect(dir.path())), ["node@26.14.0"]);
    }

    #[test]
    fn a_broken_marker_file_still_names_its_kind() {
        let dir = project(&[
            ("package.json", "{not json"),
            ("rust-toolchain.toml", "= broken"),
        ]);
        assert_eq!(
            refs(&detect(dir.path())),
            ["rust@1.100.1", &userland(), "node@26.14.0"]
        );
    }

    /// The userland comes only with rust: a C project shows no file.
    #[test]
    fn the_userland_comes_with_rust_only() {
        let dir = project(&[("package.json", "{}"), ("Makefile", "all:\n")]);
        assert_eq!(refs(&detect(dir.path())), ["node@26.14.0"]);
    }

    #[test]
    fn every_default_is_a_reference_poet_sandbox_takes() {
        for (kind, version) in DEFAULT_VERSIONS {
            let text = format!("{}@{version}", kind.name());
            poet_sandbox_packs::PackRef::parse(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        }
    }

    #[test]
    fn detect_in_dirs_merges_subdir_before_root_without_duplicates() {
        let root = project(&[
            ("package.json", "{}"),
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.90.0\"\n"),
        ]);
        let sub = root.path().join("measurements/bench");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("Cargo.toml"), "[package]\nname = \"bench\"\n").unwrap();
        fs::write(
            sub.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.95.0\"\n",
        )
        .unwrap();

        // Subdir pin wins for rust, while root contributes node.
        let found = detect_in_dirs(&[sub.as_path(), root.path(), sub.as_path()]);
        assert_eq!(refs(&found), ["rust@1.95.0", &userland(), "node@26.14.0"]);
    }

    #[test]
    fn detect_in_dirs_finds_rust_in_subdir_when_root_has_no_manifest() {
        let root = project(&[("README.md", "# workspace\n")]);
        let sub = root.path().join("measurements/triage");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("Cargo.toml"), "[package]\nname = \"triage\"\n").unwrap();

        assert!(detect(root.path()).is_empty());
        let found = detect_in_dirs(&[sub.as_path(), root.path()]);
        assert_eq!(refs(&found), ["rust@1.100.1", &userland()]);
    }

    #[test]
    fn ensure_toolchains_adds_missing_kinds_preserves_pins_and_rejects_unknown() {
        let dir = project(&[("rust-toolchain.toml", "[toolchain]\nchannel = \"1.92.0\"\n")]);
        let (mut file, mut detected) = crate::zero_config_file(4, dir.path(), true);

        // Bare `rust` keeps the pinned 1.92.0; bare `python` adds default python.
        ensure_toolchains(&mut file, &mut detected, &["rust".into(), "python".into()]).unwrap();
        assert_eq!(
            file.toolchains,
            ["rust@1.92.0", &userland(), "python@3.13.18"]
        );

        // Exact `python@3.12.4` overrides the auto-added default.
        ensure_toolchains(&mut file, &mut detected, &["python@3.12.4".into()]).unwrap();
        assert_eq!(
            file.toolchains,
            ["rust@1.92.0", &userland(), "python@3.12.4"]
        );

        // Bare `rust` on an empty policy brings userland too.
        let mut empty = crate::default_file(4);
        let mut empty_detected = Vec::new();
        ensure_toolchains(&mut empty, &mut empty_detected, &["rust".into()]).unwrap();
        assert_eq!(empty.toolchains, ["rust@1.100.1", &userland()]);

        // Unknown toolchain name is refused.
        assert!(ensure_toolchains(&mut empty, &mut empty_detected, &["ruby".into()]).is_err());
        assert!(
            ensure_toolchains(&mut empty, &mut empty_detected, &["rust@latest".into()]).is_err()
        );
    }
}

//! The toolchains a project uses, as `poet-sandbox-packs` reads them from the project's own files:
//! `rust`, `node`, `go` and `python`, each with the file that showed it and its version. The version
//! is the project's exact pin, which the pack installer builds whatever it is, else `poet-sandbox`'s
//! default for the kind ([`DEFAULT_VERSIONS`]). A Rust project also brings the `userland`, whose C
//! compiler Rust calls as `cc` to link on Linux.

#[cfg(test)]
use std::fs;
use std::path::Path;

use poet_sandbox_packs::Kind;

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
}

//! The toolchains a project uses (ADR 0051), as potion reads them from the project's own files
//! (ADR 0074): `rust`, `node` and `go`, each with the file that showed it and its pin. The version
//! is the project's pin when the catalog has it, else the catalog's newest for the architecture. A
//! Rust project also brings `gcc`, the linker Rust calls as `cc` on Linux (ADR 0052).

#[cfg(test)]
use std::fs;
use std::path::Path;

use ampoule_toolchain::Catalog;

/// One toolchain a project uses, as a policy's `toolchains` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// The tool, as the catalog names it.
    pub tool: String,
    /// The version the policy names: the project's pin, or the catalog's newest.
    pub version: String,
    /// The marker file that showed the tool, relative to the project's folder.
    pub file: String,
    /// The project's pin when the catalog does not have it, so `version` is the catalog's instead.
    pub pin_not_in_catalog: Option<String>,
}

impl Detected {
    /// The pack as a policy names it: `TOOL@VERSION`.
    pub fn reference(&self) -> String {
        format!("{}@{}", self.tool, self.version)
    }
}

/// The toolchains the project at `folder` uses, for which `catalog` has a pack on `arch`, in the
/// order rust, node, go. A tool the catalog has no pack of is left out. A pin potion could not read
/// (a broken or unreadable file) counts as no pin.
pub fn detect(folder: &Path, catalog: &Catalog, arch: &str) -> Vec<Detected> {
    let mut found = Vec::new();
    for need in potion::needs(&potion_fs::Folder::new(folder)) {
        let tool = need.kind.name();
        let Some(newest) = newest_of(catalog, tool, arch) else {
            continue;
        };
        let has = |version: &str| {
            catalog
                .packs()
                .iter()
                .any(|p| p.tool == tool && p.arch == arch && p.version == version)
        };
        let (version, pin_not_in_catalog) = match need.pin.exact() {
            Some(pin) if has(pin) => (pin.to_string(), None),
            Some(pin) => (newest.to_string(), Some(pin.to_string())),
            None => (newest.to_string(), None),
        };
        found.push(Detected {
            tool: tool.to_string(),
            version,
            file: need.file.clone(),
            pin_not_in_catalog,
        });
        if tool == "rust" {
            if let Some(linker) = newest_of(catalog, LINKER, arch) {
                found.push(Detected {
                    tool: LINKER.to_string(),
                    version: linker.to_string(),
                    file: need.file,
                    pin_not_in_catalog: None,
                });
            }
        }
    }
    found
}

/// The pack a Rust project links with: `gcc`, whose `bin/cc` Rust calls (ADR 0052).
const LINKER: &str = "gcc";

/// The catalog's newest version of `tool` for `arch`.
fn newest_of<'a>(catalog: &'a Catalog, tool: &str, arch: &str) -> Option<&'a str> {
    catalog
        .packs()
        .iter()
        .filter(|p| p.tool == tool && p.arch == arch)
        .map(|p| p.version.as_str())
        .max_by(|a, b| compare(a, b))
}

/// Versions compared part by part, as numbers where both parts are numbers.
fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    parts(a).cmp(&parts(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = "\
part rust 1.100.1 aarch64 rust https://example.org/rust-old.tar.gz 0000000000000000000000000000000000000000000000000000000000000000
tree rust 1.100.1 aarch64 1111111111111111111111111111111111111111111111111111111111111111
part rust 1.101.0 aarch64 rust https://example.org/rust.tar.gz 0000000000000000000000000000000000000000000000000000000000000000
tree rust 1.101.0 aarch64 2222222222222222222222222222222222222222222222222222222222222222
part node 26.14.0 aarch64 top https://example.org/node.tar.gz 0000000000000000000000000000000000000000000000000000000000000000
tree node 26.14.0 aarch64 3333333333333333333333333333333333333333333333333333333333333333
part go 1.27.4 aarch64 top https://example.org/go.tar.gz 0000000000000000000000000000000000000000000000000000000000000000
tree go 1.27.4 aarch64 4444444444444444444444444444444444444444444444444444444444444444
part gcc 16.2.0 aarch64 top https://example.org/gcc.tar.gz 0000000000000000000000000000000000000000000000000000000000000000
tree gcc 16.2.0 aarch64 5555555555555555555555555555555555555555555555555555555555555555
";

    fn catalog() -> Catalog {
        Catalog::parse(CATALOG).unwrap()
    }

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

    #[test]
    fn each_marker_file_names_its_tool_at_the_catalogs_newest() {
        let dir = project(&[
            ("Cargo.toml", "[package]\n"),
            ("package.json", "{}"),
            ("go.mod", "module x\n"),
        ]);
        let found = detect(dir.path(), &catalog(), "aarch64");
        assert_eq!(
            refs(&found),
            ["rust@1.101.0", "gcc@16.2.0", "node@26.14.0", "go@1.27.4"]
        );
        assert_eq!(found[0].file, "Cargo.toml");
        assert_eq!(
            found[1].file, "Cargo.toml",
            "the linker is shown by rust's file"
        );
        assert!(found.iter().all(|d| d.pin_not_in_catalog.is_none()));
    }

    #[test]
    fn nothing_is_detected_without_a_marker_or_without_a_pack_for_the_architecture() {
        let dir = project(&[("README.md", "")]);
        assert!(detect(dir.path(), &catalog(), "aarch64").is_empty());
        let dir = project(&[("Cargo.toml", "")]);
        assert!(detect(dir.path(), &catalog(), "x86_64").is_empty());
    }

    #[test]
    fn a_pin_the_catalog_has_is_used_and_one_it_lacks_is_reported() {
        let dir = project(&[(
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.100.1\"\n",
        )]);
        let found = detect(dir.path(), &catalog(), "aarch64");
        assert_eq!(refs(&found), ["rust@1.100.1", "gcc@16.2.0"]);
        assert_eq!(found[0].file, "rust-toolchain.toml");
        let dir = project(&[("go.mod", "module x\n\ngo 1.26.0\ntoolchain go1.99.0\n")]);
        let found = detect(dir.path(), &catalog(), "aarch64");
        assert_eq!(refs(&found), ["go@1.27.4"]);
        assert_eq!(found[0].pin_not_in_catalog.as_deref(), Some("1.99.0"));
    }

    #[test]
    fn a_range_or_a_channel_is_no_pin() {
        let dir = project(&[
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n"),
            ("package.json", r#"{"engines": {"node": ">=20"}}"#),
            ("go.mod", "module x\ngo 1.27\n"),
        ]);
        let found = detect(dir.path(), &catalog(), "aarch64");
        assert_eq!(
            refs(&found),
            ["rust@1.101.0", "gcc@16.2.0", "node@26.14.0", "go@1.27.4"]
        );
        assert!(found.iter().all(|d| d.pin_not_in_catalog.is_none()));
        let dir = project(&[("package.json", r#"{"engines": {"node": "v26.14.0"}}"#)]);
        assert_eq!(
            refs(&detect(dir.path(), &catalog(), "aarch64")),
            ["node@26.14.0"]
        );
    }

    #[test]
    fn a_broken_marker_file_still_names_its_tool() {
        let dir = project(&[
            ("package.json", "{not json"),
            ("rust-toolchain.toml", "= broken"),
        ]);
        assert_eq!(
            refs(&detect(dir.path(), &catalog(), "aarch64")),
            ["rust@1.101.0", "gcc@16.2.0", "node@26.14.0"]
        );
    }

    /// gcc comes only with rust: a C project shows no file, and without a gcc pack rust is alone.
    #[test]
    fn gcc_comes_with_rust_only_and_only_when_the_catalog_has_it() {
        let dir = project(&[("package.json", "{}"), ("Makefile", "all:\n")]);
        assert_eq!(
            refs(&detect(dir.path(), &catalog(), "aarch64")),
            ["node@26.14.0"]
        );
        let without = Catalog::parse(
            &CATALOG
                .lines()
                .filter(|l| !l.contains(" gcc "))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let dir = project(&[("Cargo.toml", "")]);
        assert_eq!(
            refs(&detect(dir.path(), &without, "aarch64")),
            ["rust@1.101.0"]
        );
    }
}

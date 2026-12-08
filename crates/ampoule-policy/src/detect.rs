//! The toolchains a project uses, read from its marker files (ADR 0051): `Cargo.toml` or
//! `rust-toolchain.toml` for `rust`, `package.json` for `node`, `go.mod` for `go`. The version is the
//! project's own pin when the catalog has it, else the catalog's newest for the architecture. A
//! Rust project also brings `gcc`, the linker Rust calls as `cc` on Linux (ADR 0052).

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

/// A tool, the marker files that show it in their order, and how its pin is read.
type Marker = (
    &'static str,
    &'static [&'static str],
    fn(&Path) -> Option<String>,
);

/// The toolchains the project at `folder` uses, for which `catalog` has a pack on `arch`, in the
/// order rust, node, go. A tool the catalog has no pack of is left out.
pub fn detect(folder: &Path, catalog: &Catalog, arch: &str) -> Vec<Detected> {
    let markers: [Marker; 3] = [
        (
            "rust",
            &["rust-toolchain.toml", "rust-toolchain", "Cargo.toml"],
            rust_pin,
        ),
        ("node", &["package.json"], node_pin),
        ("go", &["go.mod"], go_pin),
    ];
    let mut found = Vec::new();
    for (tool, files, pin_of) in markers {
        let Some(file) = files.iter().find(|f| folder.join(f).is_file()) else {
            continue;
        };
        let versions: Vec<&str> = catalog
            .packs()
            .iter()
            .filter(|p| p.tool == tool && p.arch == arch)
            .map(|p| p.version.as_str())
            .collect();
        let Some(newest) = versions.iter().copied().max_by(|a, b| compare(a, b)) else {
            continue;
        };
        let pin = pin_of(folder);
        let (version, pin_not_in_catalog) = match pin {
            Some(pin) if versions.contains(&pin.as_str()) => (pin, None),
            Some(pin) => (newest.to_string(), Some(pin)),
            None => (newest.to_string(), None),
        };
        found.push(Detected {
            tool: tool.to_string(),
            version,
            file: file.to_string(),
            pin_not_in_catalog,
        });
        if tool == "rust" {
            if let Some(linker) = newest_of(catalog, LINKER, arch) {
                found.push(Detected {
                    tool: LINKER.to_string(),
                    version: linker.to_string(),
                    file: file.to_string(),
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

/// An exact version, `X.Y.Z`, without a leading `v` or `=`; anything else (a range, `stable`) is no pin.
fn exact(text: &str) -> Option<String> {
    let v = text.trim().trim_start_matches(['v', '=']);
    let parts: Vec<&str> = v.split('.').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
    .then(|| v.to_string())
}

/// `channel` of `rust-toolchain.toml`, or the line of the older `rust-toolchain` file.
fn rust_pin(folder: &Path) -> Option<String> {
    if let Ok(text) = fs::read_to_string(folder.join("rust-toolchain.toml")) {
        let value: toml::Value = toml::from_str(&text).ok()?;
        return exact(value.get("toolchain")?.get("channel")?.as_str()?);
    }
    exact(
        fs::read_to_string(folder.join("rust-toolchain"))
            .ok()?
            .lines()
            .next()?,
    )
}

/// `engines.node` of `package.json`, when it names one version.
fn node_pin(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    exact(value.get("engines")?.get("node")?.as_str()?)
}

/// The `toolchain goX.Y.Z` line of `go.mod`, else its `go X.Y.Z` line.
fn go_pin(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("go.mod")).ok()?;
    let line = |key: &str| {
        text.lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(key).map(str::trim).map(str::to_string))
    };
    line("toolchain go")
        .and_then(|v| exact(&v))
        .or_else(|| line("go ").and_then(|v| exact(&v)))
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

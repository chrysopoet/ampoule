//! The parsers of the project files a pin is read from. Their input is untrusted: they never panic.

use super::{Kind, Pin};

/// An exact version, `X.Y.Z` with three parts of digits, after a leading `v` or `=` is taken off
/// and the text trimmed. Anything else (a range, a channel, two parts) is not one.
pub fn exact_version(text: &str) -> Option<String> {
    let version = text.trim().trim_start_matches(['v', '=']);
    let parts: Vec<&str> = version.split('.').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
    .then(|| version.to_string())
}

/// The files that name several kinds, each on a line or a key of its own, as mise and asdf write
/// them. In mise's order: `.mise.toml` comes before `mise.toml`, and both before `.tool-versions`.
pub const SHARED_MARKERS: [&str; 3] = [".mise.toml", "mise.toml", ".tool-versions"];

/// The pin of `kind` in the bytes of the marker file `name`, or `None` when the file does not name
/// that kind: `name` is no marker of `kind`, or a [shared](SHARED_MARKERS) file has no entry for it.
/// A shared file that is not in its format is `Some(Pin::Unparsed)` for every kind, since what it
/// names cannot be told. `Cargo.toml` pins nothing.
pub fn pin_of(kind: Kind, name: &str, bytes: &[u8]) -> Option<Pin> {
    if !kind.markers().contains(&name) {
        return None;
    }
    if SHARED_MARKERS.contains(&name) {
        return shared_pin(kind, name, bytes);
    }
    Some(own_pin(name, bytes))
}

/// The names a shared file gives a kind, as mise and asdf write them.
fn tool_names(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Rust => &["rust"],
        Kind::Node => &["node", "nodejs"],
        Kind::Go => &["go", "golang"],
        Kind::Python => &["python"],
        Kind::Userland => &[],
    }
}

/// The tool's name in a shared file, less mise's `core:` backend, is one of `kind`'s.
fn names_kind(kind: Kind, tool: &str) -> bool {
    tool_names(kind).contains(&tool.strip_prefix("core:").unwrap_or(tool))
}

fn shared_pin(kind: Kind, name: &str, bytes: &[u8]) -> Option<Pin> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Some(Pin::Unparsed);
    };
    if name == ".tool-versions" {
        return tool_versions(kind, text);
    }
    let Ok(value) = text.parse::<toml::Table>() else {
        return Some(Pin::Unparsed);
    };
    let tools = value.get("tools").and_then(|t| t.as_table())?;
    let (_, entry) = tools.iter().find(|(tool, _)| names_kind(kind, tool))?;
    Some(found(mise_version(entry).and_then(exact_version)))
}

/// A `[tools]` entry of a mise file: a version, a list whose first is the one used, or a table
/// with a `version`.
fn mise_version(entry: &toml::Value) -> Option<&str> {
    match entry {
        toml::Value::String(version) => Some(version),
        toml::Value::Array(list) => list.first().and_then(mise_version),
        toml::Value::Table(table) => table.get("version").and_then(|v| v.as_str()),
        _ => None,
    }
}

/// `.tool-versions`: lines `<tool> <version>...`, with `#` comments. The first line of the tool
/// gives its first version, the one used.
fn tool_versions(kind: Kind, text: &str) -> Option<Pin> {
    text.lines().find_map(|line| {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let tool = words.next()?;
        names_kind(kind, tool).then(|| found(words.next().and_then(exact_version)))
    })
}

/// The pin in the bytes of a marker file of one kind.
fn own_pin(name: &str, bytes: &[u8]) -> Pin {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return if matches!(
            name,
            "Cargo.toml" | "uv.lock" | "requirements.txt" | "requirements-dev.txt"
        ) {
            Pin::Unpinned
        } else {
            Pin::Unparsed
        };
    };
    match name {
        "rust-toolchain.toml" => rust_toolchain_toml(text),
        "rust-toolchain" => found(text.lines().next().and_then(exact_version)),
        ".node-version" | ".nvmrc" | ".python-version" => found(version_file(text)),
        "package.json" => package_json(text),
        "go.mod" => go_mod(text),
        "pyproject.toml" => pyproject_toml(text),
        _ => Pin::Unpinned,
    }
}

fn found(version: Option<String>) -> Pin {
    version.map_or(Pin::Unpinned, Pin::Exact)
}

/// `channel` of the `[toolchain]` table.
fn rust_toolchain_toml(text: &str) -> Pin {
    let Ok(value) = text.parse::<toml::Table>() else {
        return Pin::Unparsed;
    };
    found(
        value
            .get("toolchain")
            .and_then(|t| t.get("channel"))
            .and_then(|c| c.as_str())
            .and_then(exact_version),
    )
}

/// A version manager's file (`.node-version`, `.nvmrc`, `.python-version`): the first line that is
/// not blank or a `#` comment, without a comment after it. An alias such as `lts/*` or a version of
/// two parts pins nothing.
fn version_file(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim())
        .find(|l| !l.is_empty())
        .and_then(exact_version)
}

/// `project.requires-python`, when it names one version (`==X.Y.Z`).
fn pyproject_toml(text: &str) -> Pin {
    let Ok(value) = text.parse::<toml::Table>() else {
        return Pin::Unparsed;
    };
    found(
        value
            .get("project")
            .and_then(|p| p.get("requires-python"))
            .and_then(|r| r.as_str())
            .and_then(exact_version),
    )
}

/// `engines.node`, when it names one version.
fn package_json(text: &str) -> Pin {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Pin::Unparsed;
    };
    found(
        value
            .get("engines")
            .and_then(|e| e.get("node"))
            .and_then(|n| n.as_str())
            .and_then(exact_version),
    )
}

/// The `toolchain goX.Y.Z` line, else the `go X.Y.Z` line.
fn go_mod(text: &str) -> Pin {
    let line = |key: &str| {
        text.lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(key).map(str::trim))
    };
    found(
        line("toolchain go")
            .and_then(exact_version)
            .or_else(|| line("go ").and_then(exact_version)),
    )
}

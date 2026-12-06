//! Resolving a pack on this machine (ADR 0042): from the vendor's published checksums, the pack's
//! parts; then the parts are downloaded, checked and assembled as a run would, and the digest of the
//! tree is the pack's. What it returns is a [`Pack`] whose rows can go in a lock.

use std::path::Path;

use crate::{Download, Layout, Pack, Part, Script, Store, ToolchainError, ToolchainRef};

/// Fetches the text at `url`: a vendor's list of releases or checksums.
fn fetch_text(download: &dyn Download, url: &str) -> Result<String, ToolchainError> {
    let store = ToolchainError::StoreFailed;
    let dir = tempfile::tempdir().map_err(store)?;
    let file = dir.path().join("text");
    download
        .fetch(url, &file)
        .map_err(|source| ToolchainError::FetchFailed {
            url: url.to_string(),
            source,
        })?;
    std::fs::read_to_string(&file).map_err(store)
}

/// The vendor's list is not in the form it is published in.
fn malformed(url: &str, what: &str) -> ToolchainError {
    ToolchainError::FetchFailed {
        url: url.to_string(),
        source: std::io::Error::other(what.to_string()),
    }
}

/// The parts of a pack, from the vendor's published checksums. A tool this crate cannot resolve, and
/// a version the vendor does not list, are [`ToolchainError::Unknown`].
fn parts(
    download: &dyn Download,
    reference: &ToolchainRef,
    arch: &str,
    progress: &dyn Fn(&str),
) -> Result<Vec<Part>, ToolchainError> {
    let unknown = || ToolchainError::Unknown {
        reference: reference.to_string(),
        arch: arch.to_string(),
    };
    let version = &reference.version;
    if matches!(reference.tool.as_str(), "node" | "go" | "rust" | "zig") {
        progress(&format!(
            "reading the vendor's list for {reference} ({arch})"
        ));
    }
    let part = |layout, url: String, sha256: String| Part {
        layout,
        url,
        sha256,
    };
    match reference.tool.as_str() {
        "node" => {
            let os_arch = if arch == "aarch64" { "arm64" } else { "x64" };
            let file = format!("node-v{version}-linux-{os_arch}.tar.gz");
            let sums_url = format!("https://nodejs.org/dist/v{version}/SHASUMS256.txt");
            let sums = fetch_text(download, &sums_url)?;
            let sha = sums
                .lines()
                .find_map(|line| line.strip_suffix(&format!("  {file}")))
                .ok_or_else(unknown)?;
            Ok(vec![part(
                Layout::Top,
                format!("https://nodejs.org/dist/v{version}/{file}"),
                sha.to_string(),
            )])
        }
        "go" => {
            let os_arch = if arch == "aarch64" { "arm64" } else { "amd64" };
            let file = format!("go{version}.linux-{os_arch}.tar.gz");
            let url = "https://go.dev/dl/?mode=json&include=all";
            let list: serde_json::Value = serde_json::from_str(&fetch_text(download, url)?)
                .map_err(|_| malformed(url, "the release list is not JSON"))?;
            let sha = list
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|release| release["files"].as_array().cloned().unwrap_or_default())
                .find(|f| f["filename"] == file.as_str())
                .and_then(|f| f["sha256"].as_str().map(str::to_string))
                .ok_or_else(unknown)?;
            Ok(vec![part(
                Layout::Top,
                format!("https://dl.google.com/go/{file}"),
                sha,
            )])
        }
        "rust" => {
            let target = format!("{arch}-unknown-linux-gnu");
            let url = format!("https://static.rust-lang.org/dist/channel-rust-{version}.toml");
            let channel = fetch_text(download, &url)?;
            ["rustc", "cargo", "rust-std"]
                .iter()
                .map(|component| {
                    let head = format!("[pkg.{component}.target.{target}]\n");
                    let start = channel.find(&head).ok_or_else(unknown)? + head.len();
                    let end = channel[start..]
                        .find("\n[")
                        .map_or(channel.len(), |e| start + e);
                    let block = &channel[start..end];
                    let field = |name: &str| {
                        block
                            .lines()
                            .find_map(|l| l.strip_prefix(&format!("{name} = \"")))
                            .and_then(|v| v.strip_suffix('"'))
                            .map(str::to_string)
                            .ok_or_else(|| malformed(&url, &format!("{component} has no {name}")))
                    };
                    Ok(part(Layout::Rust, field("url")?, field("hash")?))
                })
                .collect()
        }
        "zig" => {
            let url = "https://ziglang.org/download/index.json";
            let index: serde_json::Value = serde_json::from_str(&fetch_text(download, url)?)
                .map_err(|_| malformed(url, "the index is not JSON"))?;
            let entry = &index[version.as_str()][format!("{arch}-linux")];
            let tarball = entry["tarball"].as_str().ok_or_else(unknown)?;
            let sha = entry["shasum"]
                .as_str()
                .ok_or_else(|| malformed(url, "an entry has no checksum"))?;
            Ok(vec![part(
                Layout::Top,
                tarball.to_string(),
                sha.to_string(),
            )])
        }
        _ => Err(unknown()),
    }
}

/// Resolves `reference` for `arch`: finds its parts in the vendor's published lists, downloads and
/// checks each against the vendor's SHA-256, assembles the pack, and returns it with the digest of
/// its tree. The pack is not kept anywhere: write its rows to a lock with
/// [`crate::add_to_lock`].
///
/// A tool this crate has no way to resolve, or a version the vendor does not list, is
/// [`ToolchainError::Unknown`]; a download that fails is [`ToolchainError::FetchFailed`].
pub fn resolve(
    download: &dyn Download,
    reference: &ToolchainRef,
    arch: &str,
    progress: &dyn Fn(&str),
) -> Result<Pack, ToolchainError> {
    let parts = parts(download, reference, arch, progress)?;
    // The C compiler pack's scripts (ADR 0031).
    let scripts: Vec<Script> = if reference.tool == "zig" {
        [
            ("bin/cc", "zig-cc"),
            ("bin/c++", "zig-c++"),
            ("bin/ar", "zig-ar"),
            ("bin/ranlib", "zig-ranlib"),
            ("bin/zig", "zig"),
        ]
        .iter()
        .map(|(path, name)| Script {
            path: (*path).to_string(),
            name: (*name).to_string(),
        })
        .collect()
    } else {
        vec![]
    };
    let mut pack = Pack {
        tool: reference.tool.clone(),
        version: reference.version.clone(),
        arch: arch.to_string(),
        parts,
        scripts,
        tree: String::new(),
        resolved: true,
    };
    let dir = tempfile::tempdir().map_err(ToolchainError::StoreFailed)?;
    pack.tree = Store::assemble(&pack, download, &dir.path().join("pack"), progress)?;
    // The rows read back as a catalog, so a wrong one is caught here and not in a later run.
    crate::Catalog::parse(&pack.lines())?;
    Ok(pack)
}

/// The lock of the policy file `policy`: the same path with the extension replaced by `lock`, so
/// `ampoule.toml` has `ampoule.lock` beside it (ADR 0042).
pub fn lock_path(policy: &Path) -> std::path::PathBuf {
    policy.with_extension("lock")
}

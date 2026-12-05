//! `ampoule-toolchain-catalog TOOL VERSION [ARCH]` (ADR 0030): writes the catalog lines of one pack.
//! It reads the vendor's published checksums (Node's `SHASUMS256.txt`, Go's release list, Rust's
//! channel file), downloads each part, checks it, assembles the pack as a run would, and prints the
//! `part` and `tree` lines to put in `toolchains/catalog`. The tools it knows: node, go, rust, zig,
//! and the harness crush (its `checksums.txt`, ADR 0038).

use std::process::ExitCode;

use ampoule_download::HttpDownload;
use ampoule_toolchain::{Catalog, Download, Layout, Pack, Part, Script, Store};

fn fetch_text(download: &HttpDownload, url: &str) -> Result<String, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let file = dir.path().join("text");
    download
        .fetch(url, &file)
        .map_err(|e| format!("{url}: {e}"))?;
    std::fs::read_to_string(&file).map_err(|e| e.to_string())
}

/// The parts of a pack, from the vendor's published checksums.
fn parts(
    download: &HttpDownload,
    tool: &str,
    version: &str,
    arch: &str,
) -> Result<Vec<Part>, String> {
    let part = |layout, url: String, sha256: String| Part {
        layout,
        url,
        sha256,
    };
    match tool {
        "node" => {
            let os_arch = match arch {
                "aarch64" => "arm64",
                _ => "x64",
            };
            let file = format!("node-v{version}-linux-{os_arch}.tar.gz");
            let sums = fetch_text(
                download,
                &format!("https://nodejs.org/dist/v{version}/SHASUMS256.txt"),
            )?;
            let sha = sums
                .lines()
                .find_map(|line| line.strip_suffix(&format!("  {file}")))
                .ok_or_else(|| format!("SHASUMS256.txt does not list {file}"))?;
            Ok(vec![part(
                Layout::Top,
                format!("https://nodejs.org/dist/v{version}/{file}"),
                sha.to_string(),
            )])
        }
        "go" => {
            let os_arch = match arch {
                "aarch64" => "arm64",
                _ => "amd64",
            };
            let file = format!("go{version}.linux-{os_arch}.tar.gz");
            let list: serde_json::Value = serde_json::from_str(&fetch_text(
                download,
                "https://go.dev/dl/?mode=json&include=all",
            )?)
            .map_err(|e| e.to_string())?;
            let sha = list
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|release| release["files"].as_array().cloned().unwrap_or_default())
                .find(|f| f["filename"] == file.as_str())
                .and_then(|f| f["sha256"].as_str().map(str::to_string))
                .ok_or_else(|| format!("go.dev does not list {file}"))?;
            Ok(vec![part(
                Layout::Top,
                format!("https://dl.google.com/go/{file}"),
                sha,
            )])
        }
        "rust" => {
            let target = format!("{arch}-unknown-linux-gnu");
            let channel = fetch_text(
                download,
                &format!("https://static.rust-lang.org/dist/channel-rust-{version}.toml"),
            )?;
            ["rustc", "cargo", "rust-std"]
                .iter()
                .map(|component| {
                    let head = format!("[pkg.{component}.target.{target}]\n");
                    let start = channel
                        .find(&head)
                        .ok_or_else(|| format!("the channel has no {component} for {target}"))?
                        + head.len();
                    let block = &channel[start
                        ..channel[start..]
                            .find("\n[")
                            .map_or(channel.len(), |e| start + e)];
                    let field = |name: &str| {
                        block
                            .lines()
                            .find_map(|l| l.strip_prefix(&format!("{name} = \"")))
                            .and_then(|v| v.strip_suffix('"'))
                            .map(str::to_string)
                            .ok_or_else(|| format!("{component} has no {name}"))
                    };
                    Ok(part(Layout::Rust, field("url")?, field("hash")?))
                })
                .collect()
        }
        "zig" => {
            let index: serde_json::Value = serde_json::from_str(&fetch_text(
                download,
                "https://ziglang.org/download/index.json",
            )?)
            .map_err(|e| e.to_string())?;
            let entry = &index[version][format!("{arch}-linux")];
            let url = entry["tarball"]
                .as_str()
                .ok_or_else(|| format!("index.json has no zig {version} for {arch}-linux"))?;
            let sha = entry["shasum"]
                .as_str()
                .ok_or_else(|| format!("index.json has no checksum for {url}"))?;
            Ok(vec![part(Layout::Top, url.to_string(), sha.to_string())])
        }
        "crush" => {
            let os_arch = match arch {
                "aarch64" => "arm64",
                _ => "x86_64",
            };
            let file = format!("crush_{version}_Linux_{os_arch}.tar.gz");
            let base =
                format!("https://github.com/charmbracelet/crush/releases/download/v{version}");
            let sums = fetch_text(download, &format!("{base}/checksums.txt"))?;
            let sha = sums
                .lines()
                .find_map(|line| line.strip_suffix(&format!("  {file}")))
                .ok_or_else(|| format!("checksums.txt does not list {file}"))?;
            Ok(vec![part(
                Layout::Top,
                format!("{base}/{file}"),
                sha.to_string(),
            )])
        }
        other => Err(format!(
            "{other} is not a tool this script knows: node, go, rust, zig, crush"
        )),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (tool, version, arch) = match args.as_slice() {
        [tool, version] => (tool.clone(), version.clone(), "aarch64".to_string()),
        [tool, version, arch] => (tool.clone(), version.clone(), arch.clone()),
        _ => {
            eprintln!("usage: ampoule-toolchain-catalog TOOL VERSION [ARCH]");
            return ExitCode::from(2);
        }
    };
    let download = HttpDownload::new();
    let run = || -> Result<String, String> {
        let parts = parts(&download, &tool, &version, &arch)?;
        // The C compiler pack's scripts (ADR 0031).
        let scripts: Vec<Script> = if tool == "zig" {
            [
                ("bin/cc", "zig-cc"),
                ("bin/c++", "zig-c++"),
                ("bin/ar", "zig-ar"),
                ("bin/ranlib", "zig-ranlib"),
                ("bin/zig", "zig"),
            ]
            .iter()
            .map(|(path, name)| Script {
                path: path.to_string(),
                name: name.to_string(),
            })
            .collect()
        } else if tool == "crush" {
            // The harness pack's launcher (ADR 0038).
            vec![Script {
                path: "bin/crush".to_string(),
                name: "crush".to_string(),
            }]
        } else {
            vec![]
        };
        let mut pack = Pack {
            tool: tool.clone(),
            version: version.clone(),
            arch: arch.clone(),
            parts,
            scripts,
            tree: String::new(),
        };
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let into = dir.path().join("pack");
        let say = |line: &str| eprintln!("ampoule-toolchain-catalog: {line}");
        pack.tree = Store::assemble(&pack, &download, &into, &say).map_err(|e| e.to_string())?;
        let mut lines = String::new();
        for part in &pack.parts {
            let layout = match part.layout {
                Layout::Top => "top",
                Layout::Rust => "rust",
                Layout::Root => "root",
            };
            lines.push_str(&format!(
                "part {tool} {version} {arch} {layout} {} {}\n",
                part.url, part.sha256
            ));
        }
        for script in &pack.scripts {
            lines.push_str(&format!(
                "script {tool} {version} {arch} {} {}\n",
                script.path, script.name
            ));
        }
        lines.push_str(&format!("tree {tool} {version} {arch} {}\n", pack.tree));
        // The lines read back as a catalog, so a wrong one is caught here.
        Catalog::parse(&lines).map_err(|e| e.to_string())?;
        Ok(lines)
    };
    match run() {
        Ok(lines) => {
            print!("{lines}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ampoule-toolchain-catalog: {error}");
            ExitCode::from(1)
        }
    }
}

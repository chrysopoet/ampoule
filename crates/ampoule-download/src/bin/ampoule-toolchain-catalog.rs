//! `ampoule-toolchain-catalog TOOL VERSION [ARCH]` (ADR 0030): writes the catalog lines of one pack.
//! It reads the vendor's published checksums (Node's `SHASUMS256.txt`, Go's release list, Rust's
//! channel file), downloads each part, checks it, assembles the pack as a run would, and prints the
//! `part` and `tree` lines to put in `toolchains/catalog`. The tools it knows: node, go, rust, zig.
//! With `--json` it prints the same pack as one JSON document, and an error as a JSON object with a
//! stable `code`; `--schema` prints the JSON Schema of both.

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
        other => Err(format!(
            "{other} is not a tool this script knows: node, go, rust, zig"
        )),
    }
}

/// The layouts a part can have, as the catalog and the JSON name them.
const LAYOUT_NAMES: [&str; 3] = ["top", "rust", "root"];

fn layout_name(layout: Layout) -> &'static str {
    match layout {
        Layout::Top => "top",
        Layout::Rust => "rust",
        Layout::Root => "root",
    }
}

/// The catalog lines of a pack, as `toolchains/catalog` holds them.
fn render_lines(pack: &Pack) -> String {
    let Pack {
        tool,
        version,
        arch,
        ..
    } = pack;
    let mut lines = String::new();
    for part in &pack.parts {
        lines.push_str(&format!(
            "part {tool} {version} {arch} {} {} {}\n",
            layout_name(part.layout),
            part.url,
            part.sha256
        ));
    }
    for script in &pack.scripts {
        lines.push_str(&format!(
            "script {tool} {version} {arch} {} {}\n",
            script.path, script.name
        ));
    }
    lines.push_str(&format!("tree {tool} {version} {arch} {}\n", pack.tree));
    lines
}

/// The same pack as one JSON document, in the shape of [`SCHEMA`].
fn render_json(pack: &Pack) -> serde_json::Value {
    serde_json::json!({
        "tool": pack.tool,
        "version": pack.version,
        "arch": pack.arch,
        "parts": pack.parts.iter().map(|part| serde_json::json!({
            "layout": layout_name(part.layout),
            "url": part.url,
            "sha256": part.sha256,
        })).collect::<Vec<_>>(),
        "scripts": pack.scripts.iter().map(|script| serde_json::json!({
            "path": script.path,
            "name": script.name,
        })).collect::<Vec<_>>(),
        "tree": pack.tree,
    })
}

/// What an error carries with `--json`: the code a caller matches, and a message for people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorCode {
    /// The command line is wrong (exit 2).
    Usage,
    /// The pack could not be resolved: a vendor's list, a download, a check (exit 1).
    ResolveFailed,
}

/// Every code with its exit code, the one table the schema and the exit status read.
const ERROR_CODES: [(ErrorCode, &str, u8); 2] = [
    (ErrorCode::Usage, "usage", 2),
    (ErrorCode::ResolveFailed, "resolve_failed", 1),
];

/// The code's row of [`ERROR_CODES`]; the match is exhaustive, so a code without a row does not compile.
fn error_row(code: ErrorCode) -> (&'static str, u8) {
    let index = match code {
        ErrorCode::Usage => 0,
        ErrorCode::ResolveFailed => 1,
    };
    let (_, name, exit) = ERROR_CODES[index];
    (name, exit)
}

fn render_error_json(code: ErrorCode, message: &str) -> serde_json::Value {
    serde_json::json!({ "error": { "code": error_row(code).0, "message": message } })
}

/// The JSON Schema (draft 2020-12) of the `--json` output and of its error.
fn schema() -> serde_json::Value {
    let names: Vec<&str> = ERROR_CODES.iter().map(|(_, name, _)| *name).collect();
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "ampoule-toolchain-catalog --json",
        "oneOf": [
            {
                "title": "pack",
                "type": "object",
                "additionalProperties": false,
                "required": ["tool", "version", "arch", "parts", "scripts", "tree"],
                "properties": {
                    "tool": { "type": "string" },
                    "version": { "type": "string" },
                    "arch": { "type": "string" },
                    "parts": { "type": "array", "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["layout", "url", "sha256"],
                        "properties": {
                            "layout": { "enum": LAYOUT_NAMES },
                            "url": { "type": "string" },
                            "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" }
                        }
                    }},
                    "scripts": { "type": "array", "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["path", "name"],
                        "properties": {
                            "path": { "type": "string" },
                            "name": { "type": "string" }
                        }
                    }},
                    "tree": { "type": "string", "description": "The digest of the assembled pack's tree." }
                }
            },
            {
                "title": "error",
                "type": "object",
                "additionalProperties": false,
                "required": ["error"],
                "properties": { "error": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["code", "message"],
                    "properties": {
                        "code": { "enum": names, "description": "Stable. Scripts match this, never the message." },
                        "message": { "type": "string", "description": "For people; its wording may change." }
                    }
                }}
            }
        ]
    })
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    let fail = |code: ErrorCode, message: &str| {
        if json {
            println!("{}", render_error_json(code, message));
        } else {
            eprintln!("ampoule-toolchain-catalog: {message}");
        }
        ExitCode::from(error_row(code).1)
    };
    if args == ["--schema"] {
        println!("{}", schema());
        return ExitCode::SUCCESS;
    }
    let (tool, version, arch) = match args.as_slice() {
        [tool, version] => (tool.clone(), version.clone(), "aarch64".to_string()),
        [tool, version, arch] => (tool.clone(), version.clone(), arch.clone()),
        _ => {
            return fail(
                ErrorCode::Usage,
                "usage: ampoule-toolchain-catalog [--json] TOOL VERSION [ARCH], or --schema",
            );
        }
    };
    let download = HttpDownload::new();
    let run = || -> Result<Pack, String> {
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
        // The lines read back as a catalog, so a wrong one is caught here.
        Catalog::parse(&render_lines(&pack)).map_err(|e| e.to_string())?;
        Ok(pack)
    };
    match run() {
        Ok(pack) => {
            if json {
                println!("{}", render_json(&pack));
            } else {
                print!("{}", render_lines(&pack));
            }
            ExitCode::SUCCESS
        }
        Err(error) => fail(ErrorCode::ResolveFailed, &error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack() -> Pack {
        let sha = "ab".repeat(32);
        Pack {
            tool: "zig".into(),
            version: "0.17.1".into(),
            arch: "aarch64".into(),
            parts: vec![
                Part {
                    layout: Layout::Top,
                    url: "https://example.com/zig.tar.xz".into(),
                    sha256: sha.clone(),
                },
                Part {
                    layout: Layout::Rust,
                    url: "https://example.com/rustc.tar.gz".into(),
                    sha256: sha.clone(),
                },
            ],
            scripts: vec![Script {
                path: "bin/cc".into(),
                name: "zig-cc".into(),
            }],
            tree: "cd".repeat(32),
        }
    }

    fn valid(instance: &serde_json::Value) -> bool {
        jsonschema::validator_for(&schema())
            .expect("the schema compiles")
            .is_valid(instance)
    }

    #[test]
    fn the_json_of_a_pack_is_valid_against_the_schema() {
        assert!(valid(&render_json(&pack())));
    }

    #[test]
    fn the_json_of_a_pack_says_what_the_lines_say() {
        let json = render_json(&pack());
        assert_eq!(json["tree"], "cd".repeat(32));
        assert_eq!(json["parts"][1]["layout"], "rust");
        assert_eq!(json["scripts"][0]["name"], "zig-cc");
        let lines = render_lines(&pack());
        assert!(lines.contains(&format!("tree zig 0.17.1 aarch64 {}\n", "cd".repeat(32))));
        assert!(lines.contains("script zig 0.17.1 aarch64 bin/cc zig-cc\n"));
        Catalog::parse(&lines).expect("the lines read back as a catalog");
    }

    #[test]
    fn every_error_code_has_a_valid_json_error_and_a_distinct_row() {
        for (code, name, exit) in ERROR_CODES {
            let json = render_error_json(code, "a message");
            assert!(valid(&json), "{name}");
            assert_eq!(json["error"]["code"], name);
            assert_eq!(error_row(code), (name, exit));
        }
        let mut names: Vec<_> = ERROR_CODES.iter().map(|(_, n, _)| *n).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ERROR_CODES.len());
    }

    #[test]
    fn every_layout_has_a_name_in_the_schema() {
        for layout in [Layout::Top, Layout::Rust, Layout::Root] {
            assert!(LAYOUT_NAMES.contains(&layout_name(layout)));
        }
    }

    #[test]
    fn a_pack_with_a_bad_digest_or_layout_is_refused_by_the_schema() {
        let mut json = render_json(&pack());
        json["parts"][0]["sha256"] = "not a digest".into();
        assert!(!valid(&json));
        let mut json = render_json(&pack());
        json["parts"][0]["layout"] = "zip".into();
        assert!(!valid(&json));
    }
}

//! `ampoule toolchain lock` (ADR 0042): resolves the packs a policy needs on this machine and pins
//! them in the lock beside the policy file. The rules are the toolchain crate's: how a pack is
//! resolved, what a lock holds, and where it is. This module reads the arguments and prints.

use std::io::{self, Write};
use std::path::PathBuf;

use ampoule_toolchain::{Catalog, ToolchainRef};
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// What `toolchain lock` was given.
pub struct LockArgs {
    /// The policy file whose lock is written.
    pub policy: PathBuf,
    /// The packs to lock, each `TOOL@VERSION`.
    pub refs: Vec<String>,
}

/// One pack's row in the answer.
fn pack_json(pack: &ampoule_toolchain::Pack, source: &str) -> Json {
    json!({
        "tool": pack.tool,
        "version": pack.version,
        "arch": pack.arch,
        "tree": pack.tree,
        "source": source,
        "parts": pack.parts.iter().map(|part| json!({
            "layout": match part.layout {
                ampoule_toolchain::Layout::Top => "top",
                ampoule_toolchain::Layout::Rust => "rust",
                ampoule_toolchain::Layout::Root => "root",
                ampoule_toolchain::Layout::Apk => "apk",
            },
            "url": part.url,
            "sha256": part.sha256,
        })).collect::<Vec<_>>(),
    })
}

/// Resolves each pack on this machine, downloading and checking it, and puts its rows in the lock of
/// the policy. A pack that the shipped catalog already has is reviewed, and is not locked.
pub fn lock(args: LockArgs) -> Result<Answer, CliError> {
    let refs = args
        .refs
        .iter()
        .map(|text| ToolchainRef::parse(text))
        .collect::<Result<Vec<_>, _>>()?;
    let arch = std::env::consts::ARCH;
    let lock_file = ampoule_toolchain::lock_path(&args.policy);
    let shipped = Catalog::builtin()?;
    let download = ampoule_download::HttpDownload::new();
    let say = |line: &str| {
        let _ = writeln!(io::stderr(), "ampoule: {line}");
    };
    let mut packs = vec![];
    let mut text = String::new();
    for reference in &refs {
        if let Ok(pack) = shipped.find(reference, arch) {
            text.push_str(&format!(
                "{reference} is in the shipped catalog, reviewed; nothing locked\n"
            ));
            packs.push(pack_json(pack, "reviewed"));
            continue;
        }
        let pack = ampoule_toolchain::resolve(&download, reference, arch, &say)?;
        ampoule_toolchain::add_to_lock(&lock_file, &pack)?;
        text.push_str(&format!(
            "locked {reference} for {arch}: tree {}, in {}\n",
            pack.tree,
            lock_file.display()
        ));
        packs.push(pack_json(&pack, "resolved"));
    }
    let document = json!({ "lock": lock_file.display().to_string(), "packs": packs });
    Ok(Answer {
        text,
        report: None,
        json: document,
    })
}

/// The schema of the answer, for `ampoule schema`.
pub fn lock_schema() -> Json {
    json!({
        "type": "object",
        "required": ["lock", "packs"],
        "additionalProperties": false,
        "description": "What `toolchain lock` did (ADR 0042): the lock file beside the policy, and each pack asked for.",
        "properties": {
            "lock": {"type": "string", "description": "The lock file's path: the policy file's, with the extension `lock`."},
            "packs": {"type": "array", "items": {
                "type": "object",
                "required": ["tool", "version", "arch", "tree", "source", "parts"],
                "additionalProperties": false,
                "properties": {
                    "tool": {"type": "string"},
                    "version": {"type": "string"},
                    "arch": {"enum": ["aarch64", "x86_64"]},
                    "tree": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The digest of the pack's tree."},
                    "source": {"enum": ["resolved", "reviewed"], "description": "resolved: found on this machine and written to the lock; reviewed: the shipped catalog has it, so nothing was locked."},
                    "parts": {"type": "array", "items": {
                        "type": "object",
                        "required": ["layout", "url", "sha256"],
                        "additionalProperties": false,
                        "properties": {
                            "layout": {"enum": ["top", "rust", "root", "apk"]},
                            "url": {"type": "string"},
                            "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"}
                        }
                    }}
                }
            }}
        }
    })
}

/// The lock file as an input, for `ampoule schema`: what a run reads beside the policy.
pub fn lock_file_schema() -> Json {
    json!({
        "type": "string",
        "description": "The lock file beside a policy file (its path with the extension `lock`), written by `toolchain lock` and never by hand. Lines `part TOOL VERSION ARCH LAYOUT URL SHA256`, `script TOOL VERSION ARCH PATH SCRIPT` and `tree TOOL VERSION ARCH DIGEST`, as the shipped catalog has them, and `#` comments. A run reads the policy's exact versions and takes each pack's rows from this file or from the shipped catalog; it resolves and downloads nothing for that.",
    })
}

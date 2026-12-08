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
    /// The policy file whose lock is written; `None` for the workspace's policy (ADR 0055).
    pub policy: Option<PathBuf>,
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
    let policy = match &args.policy {
        Some(policy) => policy.clone(),
        None => {
            // The workspace of the folder the command runs in (ADR 0055).
            let locations = ampoule_data::Locations::here()?;
            let here = std::env::current_dir()
                .map_err(|error| CliError::Data(ampoule_data::DataError::Io(error)))?;
            let workspace = locations.workspace_of(&here)?;
            locations.policy_file(&workspace)?
        }
    };
    let lock_file = ampoule_toolchain::lock_path(&policy);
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
        exit: 0,
        text,
        report: None,
        json: document,
    })
}

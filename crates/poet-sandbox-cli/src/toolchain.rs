//! `ampoule toolchain lock`: builds the packs a policy names on this machine, with potion's
//! installers in the install world, and pins them in the lock beside the policy file. The rules are
//! `ampoule-potion`'s: what a reference is, how a pack is built and kept, what a lock holds and where
//! it is. This module reads the arguments and prints.

use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use poet_sandbox_packs::{lock_path, read_lock, PackRef, ReadyPack};
use poet_sandbox_vm::Event;
use serde_json::{json, Value as Json};

use crate::error::CliError;
use crate::output::Answer;

/// What `toolchain lock` was given.
pub struct LockArgs {
    /// The policy file whose lock is written; `None` for the workspace's policy.
    pub policy: Option<PathBuf>,
    /// The packs to lock, each `KIND@VERSION`.
    pub refs: Vec<String>,
}

/// One pack's row in the answer.
fn pack_json(pack: &ReadyPack, locked: bool) -> Json {
    json!({
        "kind": pack.reference.kind.name(),
        "version": pack.reference.version,
        "arch": std::env::consts::ARCH,
        "digest": pack.digest,
        "image_digest": pack.image_digest,
        "source": if locked { "locked" } else { "kept" },
    })
}

/// Builds each pack that the lock does not name, or this machine does not keep, and puts its row
/// in the lock of the policy. Every reference is read first, so one that cannot be named builds
/// nothing.
pub fn lock(args: LockArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    let refs = args
        .refs
        .iter()
        .map(|text| PackRef::parse(text))
        .collect::<Result<Vec<_>, _>>()?;
    let policy = match &args.policy {
        Some(policy) => policy.clone(),
        None => {
            // The workspace of the folder the command runs in.
            let locations = poet_sandbox_data::Locations::here()?;
            let here = std::env::current_dir()
                .map_err(|error| CliError::Data(poet_sandbox_data::DataError::Io(error)))?;
            let workspace = locations.workspace_of(&here)?;
            locations.policy_file(&workspace)?
        }
    };
    let lock_file = lock_path(&policy);
    let arch = std::env::consts::ARCH;
    // A lock that cannot be read is refused before a guest is started.
    read_lock(&lock_file)?;
    let vm = crate::vm::here(interrupted)?;
    let source = poet_sandbox_policy::Source::File(policy);
    let say = |event: Event<'_>| {
        let Event::Pack(line) = event;
        let _ = writeln!(io::stderr(), "ampoule: {line}");
    };
    let mut packs = vec![];
    let mut text = String::new();
    for reference in &refs {
        let before = read_lock(&lock_file)?;
        let was = before
            .find(reference.kind, arch)
            .filter(|p| p.version == reference.version)
            .map(|p| poet_sandbox_packs::hex(&p.digest));
        let ready = vm
            .ensure_packs(std::slice::from_ref(reference), &source, &say)?
            .remove(0);
        let locked = was.is_none();
        text.push_str(&if locked {
            format!(
                "locked {reference} for {arch}: digest {}, in {}\n",
                ready.digest,
                lock_file.display()
            )
        } else {
            format!("{reference} is locked and kept: digest {}\n", ready.digest)
        });
        packs.push(pack_json(&ready, locked));
    }
    let document = json!({ "lock": lock_file.display().to_string(), "packs": packs });
    Ok(Answer {
        exit: 0,
        text,
        report: None,
        json: document,
    })
}

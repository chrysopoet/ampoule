//! Copy-on-write layer checkpoints: snapshot, list, and atomic rewind of overlay upper folders.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use poet_sandbox::{is_checkpoint_name, CheckpointInfo, Error, LAYER_UPPER, LAYER_WORK};
use poet_sandbox_upper::{
    classify, host_permissions, override_mode, set_opaque, set_override, write_whiteout, Upper,
};
use serde_json::{json, Value as Json};
use tempfile::TempDir;

use crate::sys;

use super::diff::changes;
use super::state::{now_seconds, set_permissions, State};
use super::{CHECKPOINTS, CHECKPOINT_META, LAYER};

/// Copies an overlay upper directory tree, preferring APFS copy-on-write cloning and falling
/// back to a recursive copy that preserves whiteouts, opaque folders, override modes and symlinks.
fn copy_upper_tree(from: &Path, to: &Path) -> io::Result<()> {
    if sys::clone_tree(from, to).is_ok() {
        return Ok(());
    }
    copy_upper_dir(from, to)
}

fn copy_upper_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let from_meta = fs::symlink_metadata(from)?;
    set_permissions(to, host_permissions(&from_meta))?;
    if let Some((Upper::Directory { opaque: true }, _)) = classify(from)? {
        let _ = set_opaque(to);
    }
    if let Some(mode) = override_mode(from) {
        let _ = set_override(to, mode);
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let Some((kind, _)) = classify(&src)? else {
            continue;
        };
        match kind {
            Upper::Whiteout => write_whiteout(&dst)?,
            Upper::Symlink => sys::symlink(&fs::read_link(&src)?, &dst)?,
            Upper::Directory { .. } => copy_upper_dir(&src, &dst)?,
            Upper::File => {
                sys::copy_shared(&src, &dst)?;
                if let Some(mode) = override_mode(&src) {
                    let _ = set_override(&dst, mode);
                }
            }
        }
    }
    Ok(())
}

/// Stamps every entry in a restored upper tree with the current time so a live guest refresh
/// detects rewound files even when their byte length matches the pre-rewind file.
fn touch_upper_tree(root: &Path) -> io::Result<()> {
    let mut dirs = vec![root.to_path_buf()];
    let mut all = Vec::new();
    while let Some(dir) = dirs.pop() {
        all.push(dir.clone());
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                dirs.push(path);
            } else {
                all.push(path);
            }
        }
    }
    // Touch leaves before their parent directories so parent mtimes remain current too.
    for path in all.into_iter().rev() {
        let _ = sys::touch_no_follow(&path);
    }
    Ok(())
}

pub(super) fn validate_checkpoint_name(name: &str) -> Result<(), Error> {
    if is_checkpoint_name(name) {
        Ok(())
    } else {
        Err(Error::CheckpointInvalid {
            name: name.to_string(),
        })
    }
}

fn write_checkpoint_meta(dir: &Path, info: &CheckpointInfo) -> io::Result<()> {
    let value = json!({
        "name": info.name,
        "made": info.made,
        "pending": info.pending,
    });
    fs::write(
        dir.join(CHECKPOINT_META),
        serde_json::to_vec_pretty(&value).map_err(io::Error::other)?,
    )
}

fn read_checkpoint_meta(dir: &Path, fallback_name: &str) -> io::Result<CheckpointInfo> {
    let value: Json = serde_json::from_slice(&fs::read(dir.join(CHECKPOINT_META))?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(CheckpointInfo {
        name: value["name"].as_str().unwrap_or(fallback_name).to_string(),
        made: value["made"].as_u64().unwrap_or(0),
        pending: usize::try_from(value["pending"].as_u64().unwrap_or(0)).unwrap_or(0),
    })
}

pub(super) fn save_checkpoint(
    home: &Path,
    upper: &Path,
    source: &Path,
    state: &State,
    name: &str,
) -> Result<CheckpointInfo, Error> {
    let failed = Error::WorkspaceFailed;
    let pending = changes(upper, source, &|path| state.reference(path))
        .map_err(failed)?
        .changeset
        .len();
    let root = home.join(CHECKPOINTS);
    fs::create_dir_all(&root).map_err(failed)?;
    let staging = TempDir::with_prefix_in(".checkpoint-", &root).map_err(failed)?;
    let staged_upper = staging.path().join(LAYER_UPPER);
    copy_upper_tree(upper, &staged_upper).map_err(failed)?;
    let info = CheckpointInfo {
        name: name.to_string(),
        made: now_seconds(),
        pending,
    };
    write_checkpoint_meta(staging.path(), &info).map_err(failed)?;
    let target = root.join(name);
    let old = if target.exists() {
        let backup = root.join(format!(".old-{name}-{}", now_seconds()));
        let _ = fs::remove_dir_all(&backup);
        fs::rename(&target, &backup).map_err(failed)?;
        Some(backup)
    } else {
        None
    };
    let staged_dir = staging.keep();
    if let Err(error) = fs::rename(&staged_dir, &target) {
        let _ = fs::remove_dir_all(&staged_dir);
        if let Some(backup) = old {
            let _ = fs::rename(&backup, &target);
        }
        return Err(failed(error));
    }
    if let Some(backup) = old {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(info)
}

pub(super) fn list_checkpoints(home: &Path) -> Result<Vec<CheckpointInfo>, Error> {
    let failed = Error::WorkspaceFailed;
    let root = home.join(CHECKPOINTS);
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') || !is_checkpoint_name(name) {
            continue;
        }
        let dir = entry.path();
        if !dir.join(LAYER_UPPER).is_dir() {
            continue;
        }
        let info = match read_checkpoint_meta(&dir, name) {
            Ok(info) => info,
            Err(_) => CheckpointInfo {
                name: name.to_string(),
                made: 0,
                pending: 0,
            },
        };
        found.push(info);
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

pub(super) fn rewind_to_checkpoint(
    home: &Path,
    upper: &Path,
    source: &Path,
    state: &mut State,
    name: &str,
) -> Result<CheckpointInfo, Error> {
    let failed = Error::WorkspaceFailed;
    let layer_dir = home.join(LAYER);
    let checkpoint_dir = home.join(CHECKPOINTS).join(name);
    let saved_upper = checkpoint_dir.join(LAYER_UPPER);
    if !saved_upper.is_dir() {
        return Err(Error::CheckpointUnknown {
            name: name.to_string(),
        });
    }
    let staging = TempDir::with_prefix_in(".rewind-", &layer_dir).map_err(failed)?;
    let staged_upper = staging.path().join(LAYER_UPPER);
    copy_upper_tree(&saved_upper, &staged_upper).map_err(failed)?;
    touch_upper_tree(&staged_upper).map_err(failed)?;
    let backup = layer_dir.join(format!(".upper-old-{}", now_seconds()));
    let _ = fs::remove_dir_all(&backup);
    fs::rename(upper, &backup).map_err(failed)?;
    if let Err(error) = fs::rename(&staged_upper, upper) {
        let _ = fs::rename(&backup, upper);
        return Err(failed(error));
    }
    let _ = fs::remove_dir_all(&backup);
    let work = layer_dir.join(LAYER_WORK);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(failed)?;
    let now_pending = changes(upper, source, &|path| state.reference(path))
        .map_err(failed)?
        .changeset;
    let live_paths: BTreeSet<PathBuf> = now_pending.paths().map(Path::to_path_buf).collect();
    state.first_seen.retain(|path, _| live_paths.contains(path));
    let started = state.session_started;
    for path in live_paths {
        state.first_seen.entry(path).or_insert(started);
    }
    let meta = read_checkpoint_meta(&checkpoint_dir, name).unwrap_or(CheckpointInfo {
        name: name.to_string(),
        made: 0,
        pending: now_pending.len(),
    });
    Ok(CheckpointInfo {
        name: meta.name,
        made: meta.made,
        pending: now_pending.len(),
    })
}

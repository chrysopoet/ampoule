//! Persistent store of kept overlay layers (`LayerKept`).

use std::fs;
use std::io;
use std::path::PathBuf;

use poet_sandbox::{Error, KeptCopies, KeptId, KeptInfo, Pending, Workspace, LAYER_UPPER};

use super::diff::changes;
use super::state::{check_listing, lock, now_in, now_seconds, take_lease, Locked, State};
use super::{LayerWorkspace, Place, LAYER};

/// The store of kept layers in one folder: each is `<id>/layer`, beside its
/// state, its lock and its session lease.
#[derive(Debug, Clone)]
pub struct LayerKept {
    base: PathBuf,
}

impl LayerKept {
    /// Check the entire reviewed listing under the mutation lock before applying or discarding.
    pub fn open_reviewed(
        &self,
        id: &KeptId,
        expected: Pending,
    ) -> Result<Box<dyn Workspace>, Error> {
        let mut copy = self.workspace(id, None)?;
        copy.reviewed = Some(expected);
        Ok(Box::new(copy))
    }

    /// Remove a copy only if its locked listing still matches the review.
    pub fn delete_reviewed(&self, id: &KeptId, expected: &Pending) -> Result<(), Error> {
        self.remove_copy(id, Some(expected))
    }

    fn remove_copy(&self, id: &KeptId, expected: Option<&Pending>) -> Result<(), Error> {
        let home = self.home(id)?;
        let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
        let Some(lease) = take_lease(&home)? else {
            return Err(Error::KeptCopyBusy { id: id.to_string() });
        };
        if let Some(expected) = expected {
            let state = State::load(&home).map_err(Error::WorkspaceFailed)?;
            let now = changes(
                &home.join(LAYER).join(LAYER_UPPER),
                &state.source,
                &|path| state.reference(path),
            )
            .map_err(Error::WorkspaceFailed)?;
            check_listing(expected, &now)?;
        }
        drop(lease);
        let gone = self.base.join(format!(".deleting-{id}"));
        fs::rename(&home, &gone).map_err(Error::WorkspaceFailed)?;
        crate::remove_dir_all(&gone).map_err(Error::WorkspaceFailed)
    }

    /// The store in `base`, which is made when a layer is first kept.
    pub fn new(base: impl Into<PathBuf>) -> LayerKept {
        LayerKept { base: base.into() }
    }

    pub(super) fn home(&self, id: &KeptId) -> Result<PathBuf, Error> {
        let home = self.base.join(id.as_str());
        if home.join(LAYER).join(LAYER_UPPER).is_dir() {
            Ok(home)
        } else {
            Err(Error::KeptCopyUnknown { id: id.to_string() })
        }
    }

    fn workspace(&self, id: &KeptId, session: Option<Locked>) -> Result<LayerWorkspace, Error> {
        let home = self.home(id)?;
        let state = {
            let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
            State::load(&home).map_err(Error::WorkspaceFailed)?
        };
        Ok(LayerWorkspace::new(
            &home,
            Place::Kept {
                id: id.clone(),
                session,
            },
            Some(self.base.clone()),
            &state.source,
        ))
    }
}

impl KeptCopies for LayerKept {
    fn list(&self) -> Result<Vec<KeptInfo>, Error> {
        let entries = match fs::read_dir(&self.base) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(Error::WorkspaceFailed(error)),
        };
        let mut found = vec![];
        for entry in entries {
            let entry = entry.map_err(Error::WorkspaceFailed)?;
            let Some(id) = entry.file_name().to_str().and_then(KeptId::parse) else {
                continue;
            };
            // A folder of another kind of kept copy is not read: its state can be very large.
            if let Ok(info) = self.info(&id) {
                found.push(info);
            }
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(found)
    }

    fn info(&self, id: &KeptId) -> Result<KeptInfo, Error> {
        let unknown = || Error::KeptCopyUnknown { id: id.to_string() };
        let home = self.home(id)?;
        // A folder still being made has no state yet, and is not a kept layer.
        let state = State::load(&home).map_err(|_| unknown())?;
        Ok(KeptInfo {
            id: id.clone(),
            source: state.source,
            made: state.made,
        })
    }

    fn open(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error> {
        Ok(Box::new(self.workspace(id, None)?))
    }

    fn open_for_session(&self, id: &KeptId) -> Result<Box<dyn Workspace>, Error> {
        let home = self.home(id)?;
        let Some(mut lease) = take_lease(&home)? else {
            return Err(Error::KeptCopyBusy { id: id.to_string() });
        };
        use std::io::Write;
        let _ = lease.0.set_len(0);
        let _ = writeln!(lease.0, "{} {}", std::process::id(), now_seconds());
        {
            let _lock = lock(&home).map_err(Error::WorkspaceFailed)?;
            let mut state = State::load(&home).map_err(Error::WorkspaceFailed)?;
            state.session_started = now_in(&home);
            state.save(&home).map_err(Error::WorkspaceFailed)?;
        }
        Ok(Box::new(self.workspace(id, Some(lease))?))
    }

    fn delete(&self, id: &KeptId) -> Result<(), Error> {
        self.remove_copy(id, None)
    }
}

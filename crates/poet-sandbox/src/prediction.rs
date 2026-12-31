//! A single speculative read guarded by caller-owned authority and input revisions.

use crate::{Adoption, CloneEnd, CloneSource, Error, ForkId, ForkRequest, Session};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Classification from the trusted tool catalog.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    /// An isolated read with no external effect.
    Read,
    /// A write which requires separate review.
    PrivateEdit,
    /// An effect such as network access which cannot be undone.
    External,
}

/// Complete host evidence for this call and its kept world.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Evidence {
    /// Fresh revision of the authority for this call.
    pub grant: u64,
    /// All observed dependencies, including missing paths and listings.
    pub inputs: BTreeMap<PathBuf, u64>,
}

/// A held fork. Dropping it discards the prediction.
pub struct Pending<'a> {
    session: &'a mut Session,
    id: Option<ForkId>,
    evidence: Evidence,
    call: Vec<u8>,
}

impl<'a> Pending<'a> {
    /// Check authority and coverage for the kept source before spending a fork.
    /// The resolver must return None for an incomplete or unauthorized read.
    pub fn start(
        session: &'a mut Session,
        source: &CloneSource,
        request: ForkRequest,
        effect: Effect,
        resolve: impl FnOnce(&[u8]) -> Option<Evidence>,
    ) -> Result<Option<Self>, Error> {
        if effect != Effect::Read {
            return Ok(None);
        }
        let Some(evidence) = resolve(&request.call) else {
            return Ok(None);
        };
        let call = request.call.clone();
        let id = session.fork(source, request)?;
        Ok(Some(Self {
            session,
            id: Some(id),
            evidence,
            call,
        }))
    }

    /// Check the exact accepted call and current evidence on both sides of
    /// the wait. The host must serialize use of the answer with policy changes.
    pub fn adopt(
        mut self,
        accepted: &[u8],
        effect: Effect,
        mut resolve: impl FnMut(&[u8]) -> Option<Evidence>,
    ) -> Result<Option<Box<CloneEnd>>, Error> {
        let matches = effect == Effect::Read
            && accepted == self.call
            && resolve(accepted).as_ref() == Some(&self.evidence);
        let Some(id) = self.id.take() else {
            return Ok(None);
        };
        if !matches {
            self.session.discard(&[id])?;
            return Ok(None);
        }
        let Adoption::Matched(end) = self.session.adopt(id, accepted)? else {
            return Ok(None);
        };
        Ok((resolve(accepted).as_ref() == Some(&self.evidence)).then_some(end))
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            let _ = self.session.discard(&[id]);
        }
    }
}

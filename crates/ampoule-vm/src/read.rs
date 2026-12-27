//! One host-authorized file read per disposable session.
use crate::{Prepared, Vm, VmError};
use ampoule_sandbox::{is_guest_path, GuestCommand, GuestOutcome, Receipt, Request};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// A host-assigned operation. The path names a trusted guest file, never a command.
pub struct Read<'a> {
    /// Unique within the caller's trace.
    pub id: u64,
    /// Absolute path inside the guest.
    pub path: &'a str,
    /// Includes session setup.
    pub deadline: Instant,
    /// The caller can interrupt an active command.
    pub cancelled: Arc<AtomicBool>,
}

/// The host's association. The operation number is outside the sandbox receipt signature.
pub struct ReadReport {
    /// The caller's operation number, including on refusal.
    pub id: u64,
    /// No guest command ran on refusal.
    pub result: Result<(GuestOutcome, Receipt), Refused>,
}

/// Why a guarded command was withheld before dispatch.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// Invalid path or the host no longer authorizes this exact request.
    Grant,
    /// The caller interrupted the operation.
    Cancelled,
    /// No time remains.
    Deadline,
}

impl Vm {
    /// Execute a fixed file read with the original prepared request. The trusted host
    /// must check the complete request and file (including any links) on both calls.
    /// Keep authority stable through dispatch and signal cancellation on later revocation.
    /// No retry, apply or reusable session is returned. Check exit and truncation before
    /// using the bytes. A machine failure is an error, never a reason to retry more broadly.
    pub fn guarded_read(
        &self,
        prepared: Prepared,
        read: Read<'_>,
        mut authorize: impl FnMut(&Read<'_>, &Request) -> bool,
    ) -> Result<ReadReport, VmError> {
        let id = read.id;
        let request = prepared.request().clone();
        let mut check = || {
            if !is_guest_path(read.path) || !authorize(&read, &request) {
                return Err(Refused::Grant);
            }
            if read.cancelled.load(Ordering::SeqCst) {
                return Err(Refused::Cancelled);
            }
            let left = read.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Refused::Deadline);
            }
            Ok(left)
        };
        let refused = |why| {
            Ok(ReadReport {
                id,
                result: Err(why),
            })
        };
        if let Err(why) = check() {
            return refused(why);
        }
        let mut session = self.open(prepared)?;
        let mut command = GuestCommand::new(["/usr/bin/cat", read.path]);
        command.interrupted = Some(read.cancelled.clone());
        command.timeout = match check() {
            Ok(left) => Some(left),
            Err(why) => return refused(why),
        };
        let outcome = session.session().exec(command)?;
        let receipt = session.finish()?.receipt;
        Ok(ReadReport {
            id,
            result: Ok((outcome, receipt)),
        })
    }
}

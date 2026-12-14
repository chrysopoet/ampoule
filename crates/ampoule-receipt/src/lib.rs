//! The receipt of a run in the VM sandbox: its JSON form, its
//! canonical bytes, and its signature with Ed25519 and ML-DSA-65 together, made and checked through
//! touchmark. Any product renders, signs and verifies a receipt the same way through it.
//!
//! The receipt's boundary log, its `decisions`, is a touchmark chain: one event for each network
//! decision, in order, each linked to the one before, sealed with the receipt's key. A changed
//! event fails [`verify`] at its index ([`Error::LogBroken`]).

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod key;

pub use key::ReceiptKey;
pub use touchmark::{canonical, ALGORITHM, PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

use std::fmt;
use std::path::PathBuf;

use ampoule_sandbox::{Access, Change, Decision, GrantRecord, GrantTransport, GuestExit, Receipt};
use serde_json::{json, Value as Json};
use touchmark::{ChainError, Invalid};

/// The line the signed bytes start with, which names the version of their form. The boundary log's
/// seal is made under the same line, which touchmark follows with its chain's own, so a seal is
/// never valid as a receipt's signature.
pub const SIGNED_HEADER: &[u8] = b"ampoule-receipt-17\n";

/// What went wrong with a receipt or its key. Each case has its own code.
#[derive(Debug)]
pub enum Error {
    /// The receipt does not verify: the reason says why, for people.
    Invalid(String),
    /// The document is not a run's: it has no receipt, or no signature of the expected shape.
    Malformed(String),
    /// The kept key is not one this crate made, or could not be made or used: the reason says why.
    Key(String),
    /// The secret store that keeps the key refused or is not there. Its code is the
    /// store's.
    Store(ampoule_secrets::SecretError),
    /// The boundary log is not a chain record of the expected shape: the reason names the part.
    LogMalformed(String),
    /// The boundary log's seal does not verify, or is not made with the key that signed the
    /// receipt: the reason says which.
    LogSeal(String),
    /// The boundary log differs from what was sealed from this event on: an event changed, moved,
    /// removed or added here.
    LogBroken {
        /// The index of the first event that differs, counted from 0.
        index: usize,
    },
    /// Every link of the boundary log holds, but the last is not the one sealed: its events were
    /// changed and linked again, so where cannot be told.
    LogHead,
}

impl Error {
    /// The error's stable code, which callers match.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Invalid(_) => "receipt_invalid",
            Error::Malformed(_) => "receipt_malformed",
            Error::Key(_) => "receipt_key",
            Error::Store(error) => error.code(),
            Error::LogMalformed(_) => "receipt_log_malformed",
            Error::LogSeal(_) => "receipt_log_seal",
            Error::LogBroken { .. } => "receipt_log_broken",
            Error::LogHead => "receipt_log_head",
        }
    }

    /// Every code of this crate's own; an [`Error::Store`] carries one of
    /// [`ampoule_secrets::SecretError::CODES`].
    pub const CODES: &'static [&'static str] = &[
        "receipt_invalid",
        "receipt_malformed",
        "receipt_key",
        "receipt_log_malformed",
        "receipt_log_seal",
        "receipt_log_broken",
        "receipt_log_head",
    ];
}

impl From<ampoule_secrets::SecretError> for Error {
    fn from(error: ampoule_secrets::SecretError) -> Error {
        Error::Store(error)
    }
}

/// touchmark's errors, decided on by their identity, in this crate's codes and words.
impl From<touchmark::Error> for Error {
    fn from(error: touchmark::Error) -> Error {
        match error {
            touchmark::Error::NotCanonical { .. } => Error::Malformed(error.to_string()),
            touchmark::Error::Malformed { field } => {
                Error::Malformed(format!("its signature has no {field}"))
            }
            touchmark::Error::Invalid(invalid) => Error::Invalid(match invalid {
                Invalid::Algorithm => format!("the algorithm is not {ALGORITHM}"),
                Invalid::PublicKeyLength => {
                    format!("the public key is not {PUBLIC_KEY_BYTES} bytes of hex")
                }
                Invalid::SignatureLength => {
                    format!("the signature is not {SIGNATURE_BYTES} bytes of hex")
                }
                Invalid::Ed25519 => "the Ed25519 signature does not match the receipt".to_string(),
                Invalid::MlDsa65 => {
                    "the ML-DSA-65 signature does not match the receipt".to_string()
                }
            }),
            touchmark::Error::Signing(part) => Error::Key(format!("the {part} key could not sign")),
        }
    }
}

/// touchmark's chain errors, decided on by their identity: each has its own code.
impl From<ChainError> for Error {
    fn from(error: ChainError) -> Error {
        match error {
            ChainError::Malformed { .. } => Error::LogMalformed(error.to_string()),
            ChainError::Seal(_) => Error::LogSeal(error.to_string()),
            ChainError::Broken { index } => Error::LogBroken { index },
            ChainError::Head => Error::LogHead,
        }
    }
}

impl From<touchmark_aws_lc::KeyError> for Error {
    fn from(error: touchmark_aws_lc::KeyError) -> Error {
        Error::Key(error.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(reason) => write!(f, "the receipt does not verify: {reason}"),
            Error::Malformed(reason) => write!(f, "the document is not a run's: {reason}"),
            Error::Key(reason) => write!(f, "the receipt key cannot be used ({reason})"),
            Error::Store(error) => write!(f, "the receipt key cannot be read or kept: {error}"),
            Error::LogMalformed(reason) => {
                write!(f, "the receipt's boundary log is not valid: {reason}")
            }
            Error::LogSeal(reason) => {
                write!(f, "the receipt's boundary log is not sealed: {reason}")
            }
            Error::LogBroken { index } => write!(
                f,
                "the receipt's boundary log was changed at decision {index}, counted from 0"
            ),
            Error::LogHead => write!(
                f,
                "the receipt's boundary log was changed: its last link is not the one sealed"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Store(error) => Some(error),
            _ => None,
        }
    }
}

/// A list of paths as JSON strings.
pub fn paths(list: &[PathBuf]) -> Json {
    list.iter()
        .map(|path| Json::String(ampoule_sandbox::relative_text(path)))
        .collect::<Vec<_>>()
        .into()
}

/// A list of changes as JSON: each `{"path", "kind"}`, the kind `file`, `symlink` or `directory`
///.
pub fn changes(list: &[Change]) -> Json {
    list.iter()
        .map(|change| {
            json!({
                "path": ampoule_sandbox::relative_text(&change.path),
                "kind": change.kind.as_str(),
            })
        })
        .collect::<Vec<_>>()
        .into()
}

/// A changeset as JSON: `added`, `changed` and `deleted`, each a list of [`changes`].
pub fn changeset_json(set: &ampoule_sandbox::Changeset) -> Json {
    json!({
        "added": changes(&set.added),
        "changed": changes(&set.changed),
        "deleted": changes(&set.deleted),
    })
}

/// How a command ended, as JSON.
pub fn exit_json(exit: &GuestExit) -> Json {
    match exit {
        GuestExit::Code(code) => json!({"code": code}),
        GuestExit::Signal(signal) => json!({"signal": signal}),
        GuestExit::TimedOut => json!({"timed_out": true}),
        GuestExit::Interrupted => json!({"interrupted": true}),
        GuestExit::NotStarted(reason) => json!({
            "not_started": match reason {
                sequester::NotStarted::NotFound => "not_found",
                sequester::NotStarted::NotAllowed => "not_allowed",
                sequester::NotStarted::Other => "other",
            }
        }),
    }
}

/// One grant as JSON: how it reached the guest, and for a disk the digest of its image
/// and the entries the image left out. A share has no image, so it has neither key: a receipt holds
/// no null.
fn grant_json(grant: &GrantRecord) -> Json {
    let mut json = json!({
        "host": grant.host.to_string_lossy(),
        "guest": grant.guest,
        "access": match grant.access {
            Access::ReadOnly => "ro",
            Access::ReadWrite => "rw",
        },
        "transport": match grant.transport {
            GrantTransport::Share => "share",
            GrantTransport::Disk => "disk",
        },
    });
    if let Some(digest) = &grant.image_digest {
        json["image_digest"] = json!(digest);
        json["skipped"] = json!(grant.skipped);
    }
    json
}

/// One network decision as an event of the boundary log.
fn decision_json(decision: &Decision) -> Json {
    json!({
        "host": decision.host,
        "port": decision.port,
        "path": decision.path,
        "allowed": decision.allowed,
        "allowed_by": decision.allowed_by,
        "address": decision.address.map(|address| address.to_string()),
        "substitutions": decision.substitutions,
    })
}

/// The boundary log of `decisions` as a touchmark chain, one event for each decision in order,
/// sealed by `key` under [`SIGNED_HEADER`]: the record touchmark's `check` reads.
pub fn boundary_log(decisions: &[Decision], key: &ReceiptKey) -> Result<Json, Error> {
    let mut chain = touchmark::Chain::new(touchmark_aws_lc::AwsLc);
    for decision in decisions {
        chain.append(decision_json(decision))?;
    }
    key.seal(&chain)
}

/// The receipt as JSON, in the shape `ampoule schema` describes, with its boundary log sealed by
/// `key` ([`boundary_log`]). It holds no secret value.
pub fn receipt_json(receipt: &Receipt, key: &ReceiptKey) -> Result<Json, Error> {
    Ok(json!({
        "image_digest": receipt.image_digest,
        "grants": receipt.grants.iter().map(grant_json).collect::<Vec<_>>(),
        "hosts": receipt.hosts.iter().map(|host| host.text()).collect::<Vec<_>>(),
        "bindings": receipt.bindings.iter().map(|binding| json!({
            "name": binding.name,
            "hosts": binding.hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "decisions": boundary_log(&receipt.decisions, key)?,
        "changeset": changeset_json(&receipt.changeset),
        "checks": {
            "build": receipt.checks.build,
            "interfaces": receipt.checks.interfaces,
            "mounts": receipt.checks.mounts.iter().map(|(path, read_only)| json!({
                "path": path,
                "read_only": read_only,
            })).collect::<Vec<_>>(),
        },
        "ignored": {
            "added": receipt.ignored.added,
            "changed": receipt.ignored.changed,
            "deleted": receipt.ignored.deleted,
        },
        "ports": receipt.ports,
        "sockets": receipt.sockets.iter().map(|socket| json!({
            "path": socket.path.to_string_lossy(),
            "port": socket.port,
        })).collect::<Vec<_>>(),
        "toolchains": receipt.toolchains.iter().map(|pack| json!({
            "tool": pack.tool,
            "version": pack.version,
            "digest": pack.digest,
            "image_digest": pack.image_digest,
            "resolved": pack.resolved,
        })).collect::<Vec<_>>(),
        "commands": receipt.commands.iter().map(|command| json!({
            "argv": command.argv,
            "exit": exit_json(&command.exit),
        })).collect::<Vec<_>>(),
        "policy": receipt.policy,
        "applied": changes(&receipt.applied),
        "discarded": changes(&receipt.discarded),
    }))
}

/// The bytes a receipt's signature is over: [`SIGNED_HEADER`], then the receipt's canonical form.
pub fn signed_bytes(receipt: &Json) -> Result<Vec<u8>, Error> {
    Ok(touchmark::signed_bytes(SIGNED_HEADER, receipt)?)
}

/// A receipt that verified: the key that signed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// The signer's public key, in hex.
    pub public_key: String,
}

/// Checks a run's document: its receipt's boundary log, then its `signature` over its `receipt`,
/// then that the log is sealed with the key that signed the receipt ([`Error::LogSeal`]
/// otherwise). The log is checked first, so a changed decision is [`Error::LogBroken`] at its
/// index.
pub fn verify(document: &Json) -> Result<Verified, Error> {
    let receipt = document
        .get("receipt")
        .filter(|receipt| receipt.is_object())
        .ok_or_else(|| Error::Malformed("it has no receipt".to_string()))?;
    let signature = document
        .get("signature")
        .ok_or_else(|| Error::Invalid("it has no signature".to_string()))?;
    let log = receipt
        .get("decisions")
        .ok_or_else(|| Error::Malformed("its receipt has no decisions".to_string()))?;
    let sealed = touchmark::check(&touchmark_aws_lc::AwsLc, SIGNED_HEADER, log)?;
    let public_key =
        touchmark::verify(&touchmark_aws_lc::AwsLc, SIGNED_HEADER, receipt, signature)?;
    if sealed.public_key != public_key {
        return Err(Error::LogSeal(
            "it is sealed with another key than the one that signed the receipt".to_string(),
        ));
    }
    Ok(Verified { public_key })
}

//! The receipt of a run in the VM sandbox (ADR 494k, ADR 8d5k, ADR 0044): its JSON form, its
//! canonical bytes, and its signature with Ed25519 and ML-DSA-65 together, made and checked through
//! touchmark (ADR 0072). Any product renders, signs and verifies a receipt the same way through it.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod key;

pub use key::ReceiptKey;
pub use touchmark::{canonical, ALGORITHM, PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

use std::fmt;
use std::path::PathBuf;

use ampoule_sandbox::{Access, Change, GrantRecord, GrantTransport, GuestExit, Receipt};
use serde_json::{json, Value as Json};
use touchmark::Invalid;

/// The line the signed bytes start with, which names the version of their form.
pub const SIGNED_HEADER: &[u8] = b"ampoule-receipt-16\n";

/// What went wrong with a receipt or its key. Each case has its own code.
#[derive(Debug)]
pub enum Error {
    /// The receipt does not verify: the reason says why, for people.
    Invalid(String),
    /// The document is not a run's: it has no receipt, or no signature of the expected shape.
    Malformed(String),
    /// The kept key is not one this crate made, or could not be made or used: the reason says why.
    Key(String),
    /// The secret store that keeps the key refused or is not there (ADR 0066). Its code is the
    /// store's.
    Store(ampoule_secrets::SecretError),
}

impl Error {
    /// The error's stable code, which callers match.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Invalid(_) => "receipt_invalid",
            Error::Malformed(_) => "receipt_malformed",
            Error::Key(_) => "receipt_key",
            Error::Store(error) => error.code(),
        }
    }

    /// Every code of this crate's own; an [`Error::Store`] carries one of
    /// [`ampoule_secrets::SecretError::CODES`].
    pub const CODES: &'static [&'static str] =
        &["receipt_invalid", "receipt_malformed", "receipt_key"];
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
/// (ADR 0045).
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

/// One grant as JSON (ADR 0038): how it reached the guest, and for a disk the digest of its image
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

/// The receipt as JSON, in the shape `ampoule schema` describes. It holds no secret value.
pub fn receipt_json(receipt: &Receipt) -> Json {
    json!({
        "image_digest": receipt.image_digest,
        "grants": receipt.grants.iter().map(grant_json).collect::<Vec<_>>(),
        "hosts": receipt.hosts.iter().map(|host| host.text()).collect::<Vec<_>>(),
        "bindings": receipt.bindings.iter().map(|binding| json!({
            "name": binding.name,
            "hosts": binding.hosts.iter().map(|host| host.as_str()).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "decisions": receipt.decisions.iter().map(|decision| json!({
            "host": decision.host,
            "port": decision.port,
            "path": decision.path,
            "allowed": decision.allowed,
            "allowed_by": decision.allowed_by,
            "address": decision.address.map(|address| address.to_string()),
            "substitutions": decision.substitutions,
        })).collect::<Vec<_>>(),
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
    })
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

/// Checks the signature of a run's document: its `signature` over its `receipt`.
pub fn verify(document: &Json) -> Result<Verified, Error> {
    let receipt = document
        .get("receipt")
        .filter(|receipt| receipt.is_object())
        .ok_or_else(|| Error::Malformed("it has no receipt".to_string()))?;
    let signature = document
        .get("signature")
        .ok_or_else(|| Error::Invalid("it has no signature".to_string()))?;
    let public_key =
        touchmark::verify(&touchmark_aws_lc::AwsLc, SIGNED_HEADER, receipt, signature)?;
    Ok(Verified { public_key })
}

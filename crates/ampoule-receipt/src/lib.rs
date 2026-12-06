//! The receipt of a run in the VM sandbox (ADR 0008, ADR 0019): its JSON form, its canonical bytes,
//! and its ed25519 signature. Any product renders, signs and verifies a receipt the same way through it.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod canonical;
mod key;

pub use canonical::canonical;
pub use key::ReceiptKey;

use std::fmt;
use std::io;
use std::path::PathBuf;

use ampoule_sandbox::{Access, GrantRecord, GrantTransport, GuestExit, Receipt};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{json, Value as Json};

/// The line the signed bytes start with, which names the version of their form.
pub const SIGNED_HEADER: &[u8] = b"ampoule-receipt-9\n";

/// The algorithm a signature names.
pub const ALGORITHM: &str = "ed25519";

/// What went wrong with a receipt or its key. Each case has its own code.
#[derive(Debug)]
pub enum Error {
    /// The receipt does not verify: the reason says why, for people.
    Invalid(String),
    /// The document is not a run's: it has no receipt, or no signature of the expected shape.
    Malformed(String),
    /// The key could not be read, made or kept private.
    Key(io::Error),
}

impl Error {
    /// The error's stable code, which callers match.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Invalid(_) => "receipt_invalid",
            Error::Malformed(_) => "receipt_malformed",
            Error::Key(_) => "receipt_key",
        }
    }

    /// Every code an error of this crate can carry.
    pub const CODES: &'static [&'static str] =
        &["receipt_invalid", "receipt_malformed", "receipt_key"];
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(reason) => write!(f, "the receipt does not verify: {reason}"),
            Error::Malformed(reason) => write!(f, "the document is not a run's: {reason}"),
            Error::Key(source) => write!(f, "the receipt key cannot be used ({source})"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Key(source) => Some(source),
            _ => None,
        }
    }
}

/// A list of paths as JSON strings.
pub fn paths(list: &[PathBuf]) -> Json {
    list.iter()
        .map(|path| Json::String(path.to_string_lossy().into_owned()))
        .collect::<Vec<_>>()
        .into()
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
                ampoule::NotStarted::NotFound => "not_found",
                ampoule::NotStarted::NotAllowed => "not_allowed",
                ampoule::NotStarted::Other => "other",
            }
        }),
    }
}

/// One grant as JSON (ADR 0044): how it reached the guest, and for a disk the digest of its image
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
        "changeset": {
            "added": paths(&receipt.changeset.added),
            "changed": paths(&receipt.changeset.changed),
            "deleted": paths(&receipt.changeset.deleted),
        },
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
    })
}

/// The bytes a receipt's signature is over: [`SIGNED_HEADER`], then the receipt's canonical form.
pub fn signed_bytes(receipt: &Json) -> Result<Vec<u8>, Error> {
    let mut bytes = SIGNED_HEADER.to_vec();
    bytes.extend(canonical(receipt).map_err(Error::Malformed)?);
    Ok(bytes)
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
    let field = |name: &str| {
        signature
            .get(name)
            .and_then(Json::as_str)
            .ok_or_else(|| Error::Malformed(format!("its signature has no {name}")))
    };
    if field("algorithm")? != ALGORITHM {
        return Err(Error::Invalid(format!("the algorithm is not {ALGORITHM}")));
    }
    let public_key = field("public_key")?;
    let key_bytes: [u8; 32] = unhex(public_key)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| Error::Invalid("the public key is not 32 bytes of hex".to_string()))?;
    let key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|_| Error::Invalid("the public key is not a key".to_string()))?;
    let value: [u8; 64] = unhex(field("value")?)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| Error::Invalid("the signature is not 64 bytes of hex".to_string()))?;
    key.verify(&signed_bytes(receipt)?, &Signature::from_bytes(&value))
        .map_err(|_| Error::Invalid("the signature does not match the receipt".to_string()))?;
    Ok(Verified {
        public_key: public_key.to_string(),
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

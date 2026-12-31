//! The user's receipt key: an Ed25519 key and an ML-DSA-65 key,
//! kept as their two seeds in the secret store, made the first time it is needed.

use poet_sandbox_secrets::SecretStore;
use poet_seal_aws_lc::{HybridKey, SEEDS_BYTES};
use serde_json::Value as Json;

use crate::{Error, SIGNED_HEADER};

/// A user's key for signing receipts.
pub struct ReceiptKey {
    key: HybridKey,
}

impl std::fmt::Debug for ReceiptKey {
    /// Shows the public key only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ReceiptKey({})", self.public_key())
    }
}

impl ReceiptKey {
    /// The key kept in `store` under `account`, made from the system's random source and added
    /// when there is none. When another process adds one meanwhile, that one is used, so every
    /// process signs with the key that is kept.
    pub fn load_or_create(store: &dyn SecretStore, account: &str) -> Result<ReceiptKey, Error> {
        if let Some(key) = ReceiptKey::load(store, account)? {
            return Ok(key);
        }
        let (key, seeds) = HybridKey::generate()?;
        if store.add(account, hex(seeds.as_bytes()).as_bytes())? {
            return Ok(ReceiptKey { key });
        }
        ReceiptKey::load(store, account)?
            .ok_or_else(|| Error::Key("the key was removed while it was made".to_string()))
    }

    /// The key kept in `store` under `account`, or `None` when there is none. Nothing is made.
    pub fn load(store: &dyn SecretStore, account: &str) -> Result<Option<ReceiptKey>, Error> {
        let Some(value) = store.read(account)? else {
            return Ok(None);
        };
        let seeds = std::str::from_utf8(&value)
            .ok()
            .and_then(|text| unhex(text.trim()))
            .ok_or_else(|| Error::Key("the kept key is not hex".to_string()))?;
        let seeds: [u8; SEEDS_BYTES] = seeds
            .try_into()
            .map_err(|_| Error::Key("the kept key is not 64 bytes of hex".to_string()))?;
        Ok(Some(ReceiptKey {
            key: HybridKey::from_seeds(&seeds)?,
        }))
    }

    /// Seals an empty log with this key and drops it, so what the first seal of a process sets up
    /// (about 20 ms) is paid now, off the path of a run, and not by the run's receipt. It changes
    /// nothing: a seal after it is the same as one without it.
    pub fn warm(&self) {
        let chain = poet_seal::Chain::new(poet_seal_aws_lc::AwsLc);
        let _ = self.seal(&chain);
    }

    /// The public key, in hex: the ML-DSA-65 key, then the Ed25519 key.
    pub fn public_key(&self) -> String {
        poet_seal::encode_public_key(&self.key)
    }

    /// The signature of `receipt`, as a run's document holds it: the ML-DSA-65 signature, then the
    /// Ed25519 signature, over the RFC 10073 message representative.
    pub fn sign(&self, receipt: &Json) -> Result<Json, Error> {
        Ok(poet_seal::sign(&self.key, SIGNED_HEADER, receipt)?)
    }

    /// The record of `chain`, sealed with this key under [`SIGNED_HEADER`].
    pub(crate) fn seal(
        &self,
        chain: &poet_seal::Chain<poet_seal_aws_lc::AwsLc>,
    ) -> Result<Json, Error> {
        Ok(chain.seal(&self.key, SIGNED_HEADER)?)
    }
}

/// The kept form of the seeds: hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

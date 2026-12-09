//! The user's receipt key (ADR 0016, ADR 0044, ADR 0066): an Ed25519 key and an ML-DSA-65 key,
//! kept as their two seeds in the secret store, made the first time it is needed.

use ampoule_secrets::SecretStore;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair, PqdsaKeyPair, ML_DSA_65_SIGNING};
use serde_json::{json, Value as Json};

use crate::{hex, signed_bytes, unhex, Error, ALGORITHM, SIGNATURE_BYTES};

/// The length of a seed, in bytes: Ed25519's, and ML-DSA-65's (FIPS 204).
const SEED: usize = 32;

/// A user's key for signing receipts.
pub struct ReceiptKey {
    ed25519: Ed25519KeyPair,
    ml_dsa: PqdsaKeyPair,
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
        let mut seeds = [0u8; 2 * SEED];
        aws_lc_rs::rand::fill(&mut seeds)
            .map_err(|_| Error::Key("the system's random source failed".to_string()))?;
        let key = ReceiptKey::from_seeds(&seeds)?;
        if store.add(account, hex(&seeds).as_bytes())? {
            return Ok(key);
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
        let seeds: [u8; 2 * SEED] = seeds
            .try_into()
            .map_err(|_| Error::Key("the kept key is not 64 bytes of hex".to_string()))?;
        ReceiptKey::from_seeds(&seeds).map(Some)
    }

    /// The key made from its two seeds: Ed25519's, then ML-DSA-65's.
    fn from_seeds(seeds: &[u8; 2 * SEED]) -> Result<ReceiptKey, Error> {
        let (ed25519, ml_dsa) = seeds.split_at(SEED);
        let rejected = |what: &str| Error::Key(format!("{what} seed is refused"));
        Ok(ReceiptKey {
            ed25519: Ed25519KeyPair::from_seed_unchecked(ed25519)
                .map_err(|_| rejected("the Ed25519"))?,
            ml_dsa: PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, ml_dsa)
                .map_err(|_| rejected("the ML-DSA-65"))?,
        })
    }

    /// The public key, in hex: the Ed25519 key, then the ML-DSA-65 key.
    pub fn public_key(&self) -> String {
        let mut key = self.ed25519.public_key().as_ref().to_vec();
        key.extend_from_slice(self.ml_dsa.public_key().as_ref());
        hex(&key)
    }

    /// The signature of `receipt`, as a run's document holds it: the Ed25519 signature, then the
    /// ML-DSA-65 signature, of the same signed bytes.
    pub fn sign(&self, receipt: &Json) -> Result<Json, Error> {
        let bytes = signed_bytes(receipt)?;
        let mut value = self.ed25519.sign(&bytes).as_ref().to_vec();
        let mut ml_dsa = vec![0u8; SIGNATURE_BYTES - value.len()];
        let written = self
            .ml_dsa
            .sign(&bytes, &mut ml_dsa)
            .map_err(|_| Error::Key("the ML-DSA-65 key could not sign".to_string()))?;
        value.extend_from_slice(&ml_dsa[..written]);
        Ok(json!({
            "algorithm": ALGORITHM,
            "public_key": self.public_key(),
            "value": hex(&value),
        }))
    }
}

//! The user's receipt key (ADR 0016, ADR 0044): an Ed25519 key and an ML-DSA-65 key, kept as their
//! two seeds in a file readable by its owner only, made the first time it is needed.

use std::fs;
use std::io;
use std::path::Path;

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
    /// The key in the file `path`, made, with mode 0600 in a folder of mode 0700, when there is
    /// none. A file or folder that others can read is refused.
    pub fn load_or_create(path: &Path) -> Result<ReceiptKey, Error> {
        let folder = path
            .parent()
            .ok_or_else(|| Error::Key(io::Error::other("the key has no folder")))?;
        fs::create_dir_all(folder).map_err(Error::Key)?;
        private_folder(folder)?;
        match fs::read_to_string(path) {
            Ok(text) => {
                private_file(path)?;
                let seeds = unhex(text.trim())
                    .ok_or_else(|| Error::Key(io::Error::other("the key file is not hex")))?;
                if seeds.len() == SEED {
                    return Err(Error::Key(io::Error::other(
                        "the key file holds an Ed25519 key only, the form before ML-DSA-65 \
                         signatures; a key is now two seeds of 32 bytes",
                    )));
                }
                let seeds: [u8; 2 * SEED] = seeds.try_into().map_err(|_| {
                    Error::Key(io::Error::other("the key file is not 64 bytes of hex"))
                })?;
                ReceiptKey::from_seeds(&seeds)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut seeds = [0u8; 2 * SEED];
                aws_lc_rs::rand::fill(&mut seeds).map_err(|_| {
                    Error::Key(io::Error::other("the system's random source failed"))
                })?;
                let key = ReceiptKey::from_seeds(&seeds)?;
                write_private(path, &hex(&seeds))?;
                Ok(key)
            }
            Err(error) => Err(Error::Key(error)),
        }
    }

    /// The key made from its two seeds: Ed25519's, then ML-DSA-65's.
    fn from_seeds(seeds: &[u8; 2 * SEED]) -> Result<ReceiptKey, Error> {
        let (ed25519, ml_dsa) = seeds.split_at(SEED);
        let rejected = |what: &str| Error::Key(io::Error::other(format!("{what} seed is refused")));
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
            .map_err(|_| Error::Key(io::Error::other("the ML-DSA-65 key could not sign")))?;
        value.extend_from_slice(&ml_dsa[..written]);
        Ok(json!({
            "algorithm": ALGORITHM,
            "public_key": self.public_key(),
            "value": hex(&value),
        }))
    }
}

#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(Error::Key)?;
    file.write_all(text.as_bytes()).map_err(Error::Key)
}

#[cfg(not(unix))]
fn write_private(path: &Path, text: &str) -> Result<(), Error> {
    fs::write(path, text).map_err(Error::Key)
}

#[cfg(unix)]
fn mode_is_private(path: &Path, wanted: u32) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path).map_err(Error::Key)?.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(Error::Key(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "{} is readable by others (mode {mode:o}, wanted {wanted:o})",
                path.display()
            ),
        )));
    }
    Ok(())
}

#[cfg(unix)]
fn private_file(path: &Path) -> Result<(), Error> {
    mode_is_private(path, 0o600)
}

#[cfg(unix)]
fn private_folder(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path).map_err(Error::Key)?.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        // A folder this call made has the umask's mode: make it private, once.
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(Error::Key)?;
    }
    mode_is_private(path, 0o700)
}

#[cfg(not(unix))]
fn private_file(_path: &Path) -> Result<(), Error> {
    Ok(())
}

#[cfg(not(unix))]
fn private_folder(_path: &Path) -> Result<(), Error> {
    Ok(())
}

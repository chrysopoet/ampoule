//! The user's receipt key (ADR 0019): an ed25519 key in a file readable by its owner only, made the
//! first time it is needed.

use std::fs;
use std::io;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use ring::rand::SecureRandom;
use serde_json::{json, Value as Json};

use crate::{hex, signed_bytes, unhex, Error, ALGORITHM};

/// A user's key for signing receipts.
pub struct ReceiptKey {
    signing: SigningKey,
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
                let seed: [u8; 32] = unhex(text.trim())
                    .and_then(|bytes| bytes.try_into().ok())
                    .ok_or_else(|| {
                        Error::Key(io::Error::other("the key file is not 32 bytes of hex"))
                    })?;
                Ok(ReceiptKey {
                    signing: SigningKey::from_bytes(&seed),
                })
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut seed = [0u8; 32];
                ring::rand::SystemRandom::new()
                    .fill(&mut seed)
                    .map_err(|_| {
                        Error::Key(io::Error::other("the system's random source failed"))
                    })?;
                write_private(path, &hex(&seed))?;
                Ok(ReceiptKey {
                    signing: SigningKey::from_bytes(&seed),
                })
            }
            Err(error) => Err(Error::Key(error)),
        }
    }

    /// The public key, in hex.
    pub fn public_key(&self) -> String {
        hex(self.signing.verifying_key().as_bytes())
    }

    /// The signature of `receipt`, as a run's document holds it.
    pub fn sign(&self, receipt: &Json) -> Result<Json, Error> {
        let signature = self.signing.sign(&signed_bytes(receipt)?);
        Ok(json!({
            "algorithm": ALGORITHM,
            "public_key": self.public_key(),
            "value": hex(&signature.to_bytes()),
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

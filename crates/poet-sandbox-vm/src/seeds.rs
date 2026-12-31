//! The seeds a workspace keeps (ADR zkbg): each a poet-vm image named by its SHA-256,
//! `<digest>.img`, with `<digest>.toml` beside it holding its label, the path it was made at and
//! when. The folder and its files are readable by their owner only.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use poet_sandbox::{is_sha256, Error as SandboxError, PolicyProblem};

use crate::VmError;

/// The ending of a seed's image.
const IMAGE: &str = "img";
/// The ending of the file beside it.
const INFO: &str = "toml";

/// One seed the store keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedInfo {
    /// The SHA-256 of its image, 64 lowercase hex digits: its name.
    pub digest: String,
    /// The image's length in bytes.
    pub bytes: u64,
    /// The label it was made with, for a person.
    pub label: String,
    /// The path of the copy it was made from, relative to the copy.
    pub path: String,
    /// When it was made, in seconds since the Unix epoch.
    pub made: u64,
}

/// What [`Seeds::make`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadeSeed {
    /// The seed, as the store keeps it.
    pub seed: SeedInfo,
    /// Each path asked for that the guest was not shown, in the order asked.
    pub missing: Vec<String>,
}

/// The seeds of one workspace, in its folder `seeds_dir` ([`poet_sandbox_data::Locations::seeds_dir`]).
#[derive(Debug, Clone)]
pub struct Seeds {
    dir: PathBuf,
}

fn failed(error: io::Error) -> VmError {
    VmError::Sandbox(SandboxError::WorkspaceFailed(error))
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(unix)]
fn make_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn make_private(_path: &Path) -> io::Result<()> {
    Ok(())
}

impl Seeds {
    /// The store in `dir`, which must exist.
    pub fn new(dir: impl Into<PathBuf>) -> Seeds {
        Seeds { dir: dir.into() }
    }

    fn file(&self, digest: &str, ending: &str) -> PathBuf {
        self.dir.join(format!("{digest}.{ending}"))
    }

    fn check_digest(digest: &str) -> Result<(), VmError> {
        if is_sha256(digest) {
            Ok(())
        } else {
            let bad = PolicyProblem::BadImageDigest(digest.to_string());
            Err(SandboxError::PolicyInvalid(bad).into())
        }
    }

    /// Makes a seed of what a guest sees at `path` of the upper folder `upper`, with only the
    /// paths `only` under it when any are given, and keeps it with `label`. The image is written
    /// in the store under a name of its own, made readable by its owner only, and renamed to its
    /// digest, so the store never holds half an image. The caller holds the copy against every
    /// session while this reads it.
    pub fn make(
        &self,
        upper: &Path,
        path: &str,
        only: &[String],
        label: &str,
    ) -> Result<MadeSeed, VmError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let temp = self
            .dir
            .join(format!(".making-{}-{nanos}.{IMAGE}", std::process::id()));
        let made = self.make_at(&temp, upper, path, only, label);
        if made.is_err() {
            let _ = fs::remove_file(&temp);
        }
        made
    }

    fn make_at(
        &self,
        temp: &Path,
        upper: &Path,
        path: &str,
        only: &[String],
        label: &str,
    ) -> Result<MadeSeed, VmError> {
        let written = poet_sandbox_engine::seed::write_seed(upper, path, only, temp)?;
        make_private(temp).map_err(failed)?;
        let (digest, bytes) = poet_sandbox_image::sha256_of(temp).map_err(failed)?;
        let seed = SeedInfo {
            digest,
            bytes,
            label: label.to_string(),
            path: path.to_string(),
            made: now_seconds(),
        };
        // The file beside goes first, so an image in the store always has one.
        self.write_info(&seed)?;
        fs::rename(temp, self.file(&seed.digest, IMAGE)).map_err(failed)?;
        Ok(MadeSeed {
            seed,
            missing: written.missing,
        })
    }

    fn write_info(&self, seed: &SeedInfo) -> Result<(), VmError> {
        let mut table = toml::Table::new();
        table.insert("label".into(), toml::Value::String(seed.label.clone()));
        table.insert("path".into(), toml::Value::String(seed.path.clone()));
        let made = i64::try_from(seed.made).unwrap_or(i64::MAX);
        table.insert("made".into(), toml::Value::Integer(made));
        let text = toml::to_string(&table).map_err(|e| failed(io::Error::other(e)))?;
        let target = self.file(&seed.digest, INFO);
        let beside = self.dir.join(format!(".{}.{INFO}.partial", seed.digest));
        fs::write(&beside, text).map_err(failed)?;
        make_private(&beside).map_err(failed)?;
        fs::rename(&beside, target).map_err(failed)
    }

    fn read_info(&self, digest: &str, bytes: u64) -> Result<SeedInfo, VmError> {
        let at = self.file(digest, INFO);
        let unreadable = |detail: String| {
            failed(io::Error::other(format!(
                "the seed's file {}: {detail}",
                at.display()
            )))
        };
        let text = fs::read_to_string(&at).map_err(|e| unreadable(e.to_string()))?;
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| unreadable(e.to_string()))?;
        let text_of = |key: &str| {
            table
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| unreadable(format!("no {key}")))
        };
        let made = table
            .get("made")
            .and_then(toml::Value::as_integer)
            .and_then(|n| u64::try_from(n).ok())
            .ok_or_else(|| unreadable("no made".to_string()))?;
        Ok(SeedInfo {
            digest: digest.to_string(),
            bytes,
            label: text_of("label")?,
            path: text_of("path")?,
            made,
        })
    }

    /// Every seed the store keeps, in digest order. An image without the file beside it is
    /// refused as a failure of the store, naming the file.
    pub fn list(&self) -> Result<Vec<SeedInfo>, VmError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(failed(error)),
        };
        let mut found = vec![];
        for entry in entries {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let Some(digest) = name
                .to_str()
                .and_then(|n| n.strip_suffix(&format!(".{IMAGE}")))
                .filter(|d| is_sha256(d))
            else {
                continue;
            };
            let meta = entry.metadata().map_err(failed)?;
            if meta.is_file() {
                found.push(self.read_info(digest, meta.len())?);
            }
        }
        found.sort_by(|a, b| a.digest.cmp(&b.digest));
        Ok(found)
    }

    /// The image of the seed `digest`, checked: refused with `seed_not_found` when the store holds
    /// no image of it, and with `seed_changed` when the image's SHA-256 is not `digest`. The
    /// whole image is read each time.
    pub fn image(&self, digest: &str) -> Result<PathBuf, VmError> {
        Seeds::check_digest(digest)?;
        let image = self.file(digest, IMAGE);
        let not_found = || {
            VmError::Sandbox(SandboxError::SeedNotFound {
                digest: digest.to_string(),
            })
        };
        match fs::symlink_metadata(&image) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(not_found()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(not_found()),
            Err(error) => return Err(failed(error)),
        }
        let (found, _) = poet_sandbox_image::sha256_of(&image).map_err(failed)?;
        if found != digest {
            return Err(SandboxError::SeedChanged {
                digest: digest.to_string(),
                found,
            }
            .into());
        }
        Ok(image)
    }

    /// Removes the seed `digest`: its image, then the file beside it. Refused with
    /// `seed_not_found` when the store holds no image of it.
    pub fn delete(&self, digest: &str) -> Result<(), VmError> {
        Seeds::check_digest(digest)?;
        match fs::remove_file(self.file(digest, IMAGE)) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(SandboxError::SeedNotFound {
                    digest: digest.to_string(),
                }
                .into())
            }
            Err(error) => return Err(failed(error)),
        }
        match fs::remove_file(self.file(digest, INFO)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(failed(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(error: VmError) -> &'static str {
        error.code()
    }

    /// A store, and an upper folder with a seed's folder at `target`.
    fn scratch() -> (tempfile::TempDir, Seeds, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("seeds");
        fs::create_dir(&store).unwrap();
        let upper = dir.path().join("upper");
        fs::create_dir_all(upper.join("target/debug")).unwrap();
        fs::write(upper.join("target/debug/out.bin"), "built").unwrap();
        (dir, Seeds::new(store), upper)
    }

    #[test]
    fn a_seed_is_made_listed_checked_and_deleted() {
        let (_dir, seeds, upper) = scratch();
        let only = ["debug".to_string(), "nope".to_string()];
        let made = seeds.make(&upper, "target", &only, "build cache").unwrap();
        assert_eq!(made.missing, ["nope"]);
        assert_eq!(made.seed.path, "target");
        assert_eq!(made.seed.label, "build cache");
        let listed = seeds.list().unwrap();
        assert_eq!(listed, std::slice::from_ref(&made.seed));
        let image = seeds.image(&made.seed.digest).unwrap();
        assert_eq!(fs::metadata(&image).unwrap().len(), made.seed.bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for ending in [IMAGE, INFO] {
                let file = seeds.file(&made.seed.digest, ending);
                let mode = fs::metadata(file).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{ending}");
            }
        }
        let names: Vec<_> = fs::read_dir(&seeds.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "only the image and its file: {names:?}");
        seeds.delete(&made.seed.digest).unwrap();
        assert!(seeds.list().unwrap().is_empty());
        let again = seeds.delete(&made.seed.digest).err().unwrap();
        assert_eq!(code(again), "seed_not_found");
    }

    #[test]
    fn a_seed_whose_image_differs_from_its_digest_is_refused() {
        let (_dir, seeds, upper) = scratch();
        let made = seeds.make(&upper, "target", &[], "cache").unwrap();
        let image = seeds.file(&made.seed.digest, IMAGE);
        let mut bytes = fs::read(&image).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&image, bytes).unwrap();
        let error = seeds.image(&made.seed.digest).err().unwrap();
        assert_eq!(code(error), "seed_changed");
    }

    #[test]
    fn a_seed_with_no_image_is_refused() {
        let (_dir, seeds, _upper) = scratch();
        let error = seeds.image(&"a".repeat(64)).err().unwrap();
        assert_eq!(code(error), "seed_not_found");
        let error = seeds.image("../secret").err().unwrap();
        assert_eq!(code(error), "policy_invalid");
    }

    #[test]
    fn a_failed_make_leaves_nothing_in_the_store() {
        let (_dir, seeds, upper) = scratch();
        let error = seeds.make(&upper, "absent", &[], "cache").err().unwrap();
        assert_eq!(code(error), "seed_source_missing");
        assert!(fs::read_dir(&seeds.dir).unwrap().next().is_none());
    }
}

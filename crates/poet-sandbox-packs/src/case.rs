//! A folder to install and write a pack in, outside the products' data folder, since the install
//! world makes it a workspace. A pack with names that differ only in case (the userland's Linux
//! headers, Python's terminfo) needs one that tells them apart; macOS's default volume does not. On
//! such a volume poet-sandbox makes a private sparse case-sensitive APFS disk image per build and
//! attaches it in the work folder while the pack is made, with `hdiutil`, the system's program.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::PackError;

/// The program that makes and attaches disk images on macOS, by its path, so a test can give a
/// stand-in that fails.
#[derive(Debug, Clone)]
pub struct Hdiutil {
    program: PathBuf,
}

impl Default for Hdiutil {
    fn default() -> Hdiutil {
        Hdiutil {
            program: PathBuf::from("/usr/bin/hdiutil"),
        }
    }
}

impl Hdiutil {
    /// `hdiutil` at `program`.
    pub fn at(program: impl Into<PathBuf>) -> Hdiutil {
        Hdiutil {
            program: program.into(),
        }
    }

    fn run(&self, args: &[&std::ffi::OsStr]) -> Result<(), PackError> {
        let status = Command::new(&self.program)
            .args(args)
            .status()
            .map_err(|error| PackError::CaseUnavailable {
                detail: format!("{} could not run: {error}", self.program.display()),
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(PackError::CaseUnavailable {
                detail: format!(
                    "{} {:?} failed: {status}",
                    self.program.display(),
                    args.first()
                ),
            })
        }
    }
}

/// A work folder, removed when dropped; on a disk image poet-sandbox attached, detached after.
#[derive(Debug)]
pub struct CaseFolder {
    path: PathBuf,
    _mount: Option<Mount>,
}

#[derive(Debug)]
struct Mount {
    point: PathBuf,
    image: PathBuf,
    tool: Hdiutil,
    _owner: Owner,
}

const OWNER: &str = "attachment-v1";

#[derive(Debug)]
struct Owner(fs::File);

impl Drop for Owner {
    fn drop(&mut self) {
        // A concurrent process launch can briefly retain a duplicate handle.
        let _ = self.0.unlock();
    }
}

/// What the build record says about an image and mount point observed together.
/// A preview never authorizes a detach.
#[derive(Debug, PartialEq, Eq)]
pub enum MountStatus {
    /// A build still holds the attachment's lock.
    Active,
    /// The pair matches, but the build no longer holds the lock.
    Unheld,
    /// No matching ownership record, including images from earlier versions.
    Unknown,
}

fn record_owner(private: &Path, point: &Path) -> io::Result<Owner> {
    use std::io::Write;
    let mut file = fs::File::create_new(private.join(OWNER))?;
    file.lock()?;
    file.write_all(point.as_os_str().as_encoded_bytes())?;
    Ok(Owner(file))
}

/// Inspect a pair from the system's attached image list. Never open the
/// backing image for writing or change the attachment, even for an old build.
pub fn preview_mount(image: &Path, point: &Path) -> io::Result<MountStatus> {
    use std::io::Read;
    let Some(private) = image.parent() else {
        return Ok(MountStatus::Unknown);
    };
    if image.file_name() != Some("case.sparseimage".as_ref())
        || !image.symlink_metadata()?.is_file()
        || !private.symlink_metadata()?.is_dir()
    {
        return Ok(MountStatus::Unknown);
    }
    let path = private.join(OWNER);
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(MountStatus::Unknown),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Ok(MountStatus::Unknown),
        Ok(_) => {}
    }
    let file = fs::File::open(path)?;
    let point = point.canonicalize()?;
    let expected = point.as_os_str().as_encoded_bytes();
    let mut bytes = Vec::new();
    (&file)
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != expected {
        return Ok(MountStatus::Unknown);
    }
    match file.try_lock_shared() {
        Ok(()) => {
            file.unlock()?;
            Ok(MountStatus::Unheld)
        }
        Err(fs::TryLockError::WouldBlock) => Ok(MountStatus::Active),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Whether the folder `dir` tells apart names differing only in case: a file is made, and looked
/// for under its name in upper case.
fn tells_case_apart(dir: &Path) -> io::Result<bool> {
    let probe = unique(dir, "case-probe");
    let name = probe.file_name().expect("unique adds a file name");
    fs::File::create_new(&probe)?;
    let apart = dir.join(name.to_ascii_uppercase()).try_exists();
    fs::remove_file(&probe)?;
    apart.map(|exists| !exists)
}

fn unique(root: &Path, what: &str) -> PathBuf {
    // The clock alone does not tell two folders of one process apart: on macOS it moves by the
    // microsecond, and two packs made at once took the same folder.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    root.join(format!(".{what}-{}-{nanos}-{n}", std::process::id()))
}

impl CaseFolder {
    /// A new folder in `root`, whatever its file system does with case.
    pub fn plain(root: &Path) -> Result<CaseFolder, PackError> {
        let path = unique(root, "work");
        fs::create_dir_all(&path).map_err(PackError::StoreFailed)?;
        Ok(CaseFolder { path, _mount: None })
    }

    /// A new folder that tells apart names differing only in case: in `work` when its file system
    /// does, else on its own sparse case-sensitive disk image in `images`,
    /// attached in `work` for as long as the folder lives (macOS only). On another system
    /// whose folder ignores case it is [`PackError::CaseUnavailable`].
    pub fn make(work: &Path, images: &Path, hdiutil: &Hdiutil) -> Result<CaseFolder, PackError> {
        fs::create_dir_all(work).map_err(PackError::StoreFailed)?;
        if tells_case_apart(work).map_err(PackError::StoreFailed)? {
            return CaseFolder::plain(work);
        }
        if !cfg!(target_os = "macos") {
            return Err(PackError::CaseUnavailable {
                detail: format!("{} ignores case", work.display()),
            });
        }
        fs::create_dir_all(images).map_err(PackError::StoreFailed)?;
        let mount = unique(
            &work.canonicalize().map_err(PackError::StoreFailed)?,
            "case",
        );
        let private = unique(images, "build");
        fs::create_dir(&private).map_err(PackError::StoreFailed)?;
        let image = private.join("case.sparseimage");
        let attach = || -> Result<Owner, PackError> {
            let owner = record_owner(&private, &mount).map_err(PackError::StoreFailed)?;
            hdiutil.run(&[
                "create".as_ref(),
                "-quiet".as_ref(),
                "-size".as_ref(),
                "200g".as_ref(),
                "-type".as_ref(),
                "SPARSE".as_ref(),
                "-fs".as_ref(),
                "Case-sensitive APFS".as_ref(),
                "-volname".as_ref(),
                "poet-sandbox-packs".as_ref(),
                image.as_os_str(),
            ])?;
            fs::create_dir(&mount).map_err(PackError::StoreFailed)?;
            hdiutil
                .run(&[
                    "attach".as_ref(),
                    "-quiet".as_ref(),
                    "-nobrowse".as_ref(),
                    "-mountpoint".as_ref(),
                    mount.as_os_str(),
                    image.as_os_str(),
                ])
                .inspect_err(|_| {
                    let _ = fs::remove_dir(&mount);
                })?;
            Ok(owner)
        };
        let owner = attach().inspect_err(|_| {
            // A failed attach might still have left a live mount.
            if matches!(mount.try_exists(), Ok(false)) {
                let _ = fs::remove_file(&image);
                let _ = fs::remove_file(private.join(OWNER));
                let _ = fs::remove_dir(&private);
            }
        })?;
        let folder = CaseFolder {
            path: mount.join("work"),
            _mount: Some(Mount {
                point: mount,
                image,
                tool: hdiutil.clone(),
                _owner: owner,
            }),
        };
        fs::create_dir_all(&folder.path).map_err(PackError::StoreFailed)?;
        Ok(folder)
    }

    /// The folder.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Makes `path` and everything under it removable, then removes it: a pack's folders may be
/// read-only.
pub(crate) fn remove_tree(path: &Path) {
    #[cfg(unix)]
    fn open_up(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = fs::symlink_metadata(path) else {
            return;
        };
        if meta.is_dir() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    open_up(&entry.path());
                }
            }
        }
    }
    #[cfg(unix)]
    open_up(path);
    let _ = fs::remove_dir_all(path);
}

impl Drop for CaseFolder {
    fn drop(&mut self) {
        remove_tree(&self.path);
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        if self
            .tool
            .run(&[
                "detach".as_ref(),
                "-quiet".as_ref(),
                "-force".as_ref(),
                self.point.as_os_str(),
            ])
            .is_ok()
        {
            let _ = fs::remove_dir(&self.point);
            let _ = fs::remove_file(&self.image);
            if let Some(dir) = self.image.parent() {
                let _ = fs::remove_file(dir.join(OWNER));
                let _ = fs::remove_dir(dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_requires_the_recorded_pair_and_a_released_lock() {
        let dir = tempfile::tempdir().unwrap();
        let point = dir.path().canonicalize().unwrap();
        let image = point.join("case.sparseimage");
        fs::write(&image, "legacy").unwrap();
        assert_eq!(preview_mount(&image, &point).unwrap(), MountStatus::Unknown);
        let owner = record_owner(&point, &point).unwrap();
        let duplicate = owner.0.try_clone().unwrap();
        assert_eq!(preview_mount(&image, &point).unwrap(), MountStatus::Active);
        drop(owner);
        let other = point.parent().unwrap();
        assert_eq!(preview_mount(&image, other).unwrap(), MountStatus::Unknown);
        assert_eq!(preview_mount(&image, &point).unwrap(), MountStatus::Unheld);
        drop(duplicate);
        assert_eq!(fs::read(&image).unwrap(), b"legacy");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "interrupts a disposable APFS build beside a live one"]
    fn an_interrupted_build_can_be_previewed_beside_a_live_build() {
        const CHILD: &str = "POET_SANDBOX_INTERRUPTED_BUILD_FIXTURE";
        if let Some(base) = std::env::var_os(CHILD) {
            let base = PathBuf::from(base);
            let _folder = CaseFolder::make(&base, &base, &Hdiutil::default()).unwrap();
            // Exit without running destructors, as on interruption.
            std::process::exit(0);
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        assert!(!tells_case_apart(&root).unwrap());
        let tool = Hdiutil::default();
        let live = CaseFolder::make(&root, &root, &tool).unwrap();
        let active = live._mount.as_ref().unwrap();
        let child = root.join("child");
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "an_interrupted_build_can_be_previewed_beside_a_live_build",
            ])
            .env(CHILD, &child)
            .status()
            .unwrap();
        assert!(status.success());
        let find = |prefix: &str| {
            child
                .read_dir()
                .unwrap()
                .flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with(prefix))
                .unwrap()
                .path()
        };
        let image = find(".build-").join("case.sparseimage");
        let point = find(".case-");
        let preview = preview_mount(&image, &point);
        let retained = point.join("work").is_dir();
        // Only this test's child created an attachment inside this fresh directory.
        tool.run(&["detach".as_ref(), point.as_os_str()]).unwrap();
        assert!(retained);
        assert_eq!(preview.unwrap(), MountStatus::Unheld);
        assert_eq!(
            preview_mount(&active.image, &active.point).unwrap(),
            MountStatus::Active
        );
        assert!(live.path().is_dir());
    }

    #[test]
    fn a_plain_folder_is_made_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = CaseFolder::plain(dir.path()).unwrap();
        let path = folder.path().to_path_buf();
        fs::write(path.join("x"), b"1").unwrap();
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn folders_made_at_once_in_one_process_are_each_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let folders: Vec<CaseFolder> = std::thread::scope(|scope| {
            let made: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        (0..50)
                            .map(|_| CaseFolder::plain(dir.path()).unwrap())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            made.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        let paths: std::collections::BTreeSet<_> =
            folders.iter().map(|f| f.path().to_path_buf()).collect();
        assert_eq!(paths.len(), folders.len(), "two packs shared a folder");
    }

    /// On a volume that ignores case, a failing `hdiutil` is `toolchain_case_unavailable` and
    /// leaves no mount folder.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_failing_hdiutil_is_case_unavailable_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        if tells_case_apart(dir.path()).unwrap() {
            return; // This machine's temporary folder tells case apart: nothing to make.
        }
        let fake = dir.path().join("hdiutil");
        fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let (work, images) = (dir.path().join("work"), dir.path().join("toolchains"));
        let error = CaseFolder::make(&work, &images, &Hdiutil::at(&fake)).unwrap_err();
        assert_eq!(error.code(), "toolchain_case_unavailable");
        for folder in [&work, &images] {
            let left: Vec<_> = fs::read_dir(folder).unwrap().flatten().collect();
            assert!(left.is_empty(), "{left:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn failed_detach_preserves_the_backing_image() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("case.sparseimage");
        fs::write(&image, "still in use").unwrap();
        drop(Mount {
            point: dir.path().join("mount"),
            image: image.clone(),
            tool: Hdiutil::at("/usr/bin/false"),
            _owner: record_owner(dir.path(), &dir.path().join("mount")).unwrap(),
        });
        assert_eq!(fs::read_to_string(image).unwrap(), "still in use");
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "mounts two disposable case-sensitive APFS images"]
    fn overlapping_builds_keep_independent_case_sensitive_files() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        let images = dir.path().join("images");
        let tool = Hdiutil::default();
        let first = CaseFolder::make(&work, &images, &tool).unwrap();
        fs::write(first.path().join("name"), "first").unwrap();
        fs::write(first.path().join("NAME"), "FIRST").unwrap();
        let second = CaseFolder::make(&work, &images, &tool).unwrap();
        assert!(!second.path().join("name").exists());
        fs::write(second.path().join("name"), "second").unwrap();
        fs::write(second.path().join("NAME"), "SECOND").unwrap();
        assert_eq!(fs::read(first.path().join("name")).unwrap(), b"first");
        assert_eq!(fs::read(first.path().join("NAME")).unwrap(), b"FIRST");
        drop(first);
        assert_eq!(fs::read(second.path().join("name")).unwrap(), b"second");
        assert_eq!(fs::read(second.path().join("NAME")).unwrap(), b"SECOND");
        drop(second);
        assert_eq!(work.read_dir().unwrap().count(), 0);
        if images.exists() {
            assert_eq!(images.read_dir().unwrap().count(), 0);
        }
    }

    /// The real `hdiutil` makes a folder that tells case apart on macOS's default volume.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "mounts a disk image"]
    fn a_case_folder_tells_names_apart_and_is_detached_after() {
        let dir = tempfile::tempdir().unwrap();
        let (work, images) = (dir.path().join("work"), dir.path().join("toolchains"));
        let folder = CaseFolder::make(&work, &images, &Hdiutil::default()).unwrap();
        assert!(tells_case_apart(folder.path()).unwrap());
        let mount = folder.path().parent().unwrap().to_path_buf();
        drop(folder);
        assert!(
            !mount.exists(),
            "the mount folder is removed after the detach"
        );
    }
}

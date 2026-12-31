//! Writing the scripts that tests run.

use std::path::Path;

/// Writes `text` to `path` as an executable file, for a test that runs it.
///
/// `cp`, another process, writes the file, so the test process never has it open for writing. The
/// tests of a binary run in parallel, and a process that another test starts holds a copy of every
/// file this process has open until it execs. A script still open in such a process cannot be
/// run: Linux refuses it with `ETXTBSY` ("Text file busy"), so the test fails at random.
///
/// Panics if the file cannot be written, which a test has no way to recover from.
#[cfg(unix)]
pub fn write_executable(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    let staging = std::path::PathBuf::from(format!("{}.staged", path.display()));
    std::fs::write(&staging, text).expect("the script's text");
    let copied = std::process::Command::new("cp")
        .arg(&staging)
        .arg(path)
        .status()
        .expect("cp");
    assert!(copied.success(), "cp ended with {copied}");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("its mode");
}

/// Writes `text` to `path` (not executable on this system).
#[cfg(not(unix))]
pub fn write_executable(path: &Path, text: &str) {
    std::fs::write(path, text).expect("the script's text");
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_written_script_runs_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("run.sh");
        write_executable(&script, "#!/bin/sh\necho ran\n");
        let output = std::process::Command::new(&script).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "ran\n");
    }
}

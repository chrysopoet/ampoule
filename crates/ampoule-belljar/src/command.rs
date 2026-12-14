//! A command in a belljar world: its program found in the image, and the shell line that gives it
//! its environment, its folder and a standard error of its own (ADR nbn5). belljar starts a program
//! with an empty environment, at the root, with descriptors 1 and 2 together, so the command runs
//! through the image's `/bin/sh`, which sets all three and replaces itself with the program.

use carboy::{Entry, Image, Kind};
use sequester::NotStarted;

/// The `PATH` a command gets unless it sets one: the one the microVM's agent starts with.
pub const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// The `HOME` a command gets unless it sets one.
pub const DEFAULT_HOME: &str = "/root";

/// The shell each command runs through.
pub const SHELL: &[u8] = b"/bin/sh";

/// Where a run's standard error is written, in its layer. It is read back, and never reaches a
/// folder of the host.
pub const STDERR_FILE: &[u8] = b".ampoule-belljar-stderr";

/// How many links a lookup follows before it gives up, as Linux does.
const LINK_LIMIT: usize = 40;

/// Finds `path` in `image` as Linux would from the folder `from` (a path of the world), following
/// every link, an absolute target from the world's root. `None` when it is not there.
pub fn lookup<'a>(image: &Image<'a>, from: &[u8], path: &[u8]) -> Option<Entry<'a>> {
    let mut parts: Vec<Vec<u8>> = vec![];
    let start: Vec<u8> = if path.first() == Some(&b'/') {
        path.to_vec()
    } else {
        [b"/", from, b"/", path].concat()
    };
    let mut todo: Vec<Vec<u8>> = components(&start);
    todo.reverse();
    let mut links = 0;
    while let Some(name) = todo.pop() {
        match name.as_slice() {
            b"." => continue,
            b".." => {
                parts.pop();
                continue;
            }
            _ => {}
        }
        parts.push(name);
        let joined = parts.join(&b'/');
        let entry = image.find(&joined).ok()??;
        if entry.kind() == Kind::Symlink {
            links += 1;
            if links > LINK_LIMIT {
                return None;
            }
            let target = image.link_target(&entry).ok()?;
            parts.pop();
            if target.first() == Some(&b'/') {
                parts.clear();
            }
            let mut more = components(target);
            more.reverse();
            todo.extend(more);
        }
    }
    if parts.is_empty() {
        return image.root().ok();
    }
    image.find(&parts.join(&b'/')).ok()?
}

fn components(path: &[u8]) -> Vec<Vec<u8>> {
    path.split(|b| *b == b'/')
        .filter(|part| !part.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

/// Whether an entry is a file a program may be run from: a file with an execute bit.
fn runnable(entry: &Entry<'_>) -> Result<(), NotStarted> {
    if entry.kind() != Kind::File {
        return Err(NotStarted::NotAllowed);
    }
    if entry.mode() & 0o111 == 0 {
        return Err(NotStarted::NotAllowed);
    }
    Ok(())
}

/// Finds the program a command names, as a shell would: a name with a `/` from `dir`, any other
/// name in each folder of `path`. A name found nowhere is [`NotStarted::NotFound`]; a name found
/// only as something that cannot be run is [`NotStarted::NotAllowed`].
pub fn find_program(
    image: &Image<'_>,
    dir: &[u8],
    path: &[u8],
    name: &[u8],
) -> Result<(), NotStarted> {
    if name.is_empty() {
        return Err(NotStarted::NotFound);
    }
    if name.contains(&b'/') {
        let entry = lookup(image, dir, name).ok_or(NotStarted::NotFound)?;
        return runnable(&entry);
    }
    let mut found = Err(NotStarted::NotFound);
    for folder in path.split(|b| *b == b':') {
        let folder = if folder.is_empty() { dir } else { folder };
        if let Some(entry) = lookup(image, dir, &[folder, b"/", name].concat()) {
            match runnable(&entry) {
                Ok(()) => return Ok(()),
                Err(reason) => found = Err(reason),
            }
        }
    }
    found
}

/// Whether `name` may be set with `export`: a shell variable's name.
fn exportable(name: &[u8]) -> bool {
    !name.is_empty()
        && !name[0].is_ascii_digit()
        && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// `value` in single quotes, as a shell reads it back byte for byte.
fn quoted(value: &[u8]) -> Vec<u8> {
    let mut out = vec![b'\''];
    for b in value {
        if *b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(*b);
        }
    }
    out.push(b'\'');
    out
}

/// Where a command's standard error goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorStream {
    /// To [`STDERR_FILE`] in the run's layer, so it comes back apart from the output.
    Apart,
    /// With the output, as belljar gives descriptors 1 and 2: for a command kept for clones, whose
    /// world has no layer.
    WithOutput,
}

/// The shell line a command runs through: its standard error to [`STDERR_FILE`] when `stderr` is
/// [`ErrorStream::Apart`], its environment set on top of `HOME` and `PATH`, its folder, then the
/// program in the shell's place with the arguments that follow the line. A variable whose name a
/// shell cannot set is [`NotStarted::Other`].
pub fn shell_line(
    env: &[(Vec<u8>, Vec<u8>)],
    dir: &[u8],
    stderr: ErrorStream,
) -> Result<Vec<u8>, NotStarted> {
    let mut line = vec![];
    if stderr == ErrorStream::Apart {
        line.extend_from_slice(b"exec 2>/");
        line.extend_from_slice(STDERR_FILE);
        line.extend_from_slice(b" || exit 126; ");
    }
    line.extend_from_slice(b"export HOME=");
    line.extend_from_slice(&quoted(DEFAULT_HOME.as_bytes()));
    line.extend_from_slice(b" PATH=");
    line.extend_from_slice(&quoted(DEFAULT_PATH.as_bytes()));
    for (name, value) in env {
        if !exportable(name) {
            return Err(NotStarted::Other);
        }
        line.extend_from_slice(b"; export ");
        line.extend_from_slice(name);
        line.push(b'=');
        line.extend_from_slice(&quoted(value));
    }
    line.extend_from_slice(b"; cd ");
    line.extend_from_slice(&quoted(dir));
    line.extend_from_slice(b" || exit 126; exec \"$@\"");
    Ok(line)
}

/// The `PATH` of a command's environment, or the default.
pub fn path_of(env: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    env.iter()
        .rev()
        .find(|(name, _)| name == b"PATH")
        .map(|(_, value)| value.clone())
        .unwrap_or_else(|| DEFAULT_PATH.as_bytes().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::fs;

    #[cfg(unix)]
    fn image(build: impl FnOnce(&std::path::Path)) -> (tempfile::TempDir, carboy_fs::MappedImage) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        build(&root);
        let path = dir.path().join("world.img");
        carboy_fs::snapshot(&carboy_walk::DirSource::new(&root), &path).unwrap();
        let mapped = carboy_fs::MappedImage::open(&path).unwrap();
        (dir, mapped)
    }

    #[cfg(unix)]
    fn executable(path: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, "x").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_through_links_and_the_path() {
        let (_dir, mapped) = image(|root| {
            fs::create_dir_all(root.join("usr/bin")).unwrap();
            executable(&root.join("usr/bin/busybox"));
            std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
            std::os::unix::fs::symlink("/usr/bin/busybox", root.join("usr/bin/sh")).unwrap();
            fs::write(root.join("usr/bin/plain"), "not runnable").unwrap();
            fs::create_dir_all(root.join("work")).unwrap();
        });
        let image = mapped.image();
        let entry = lookup(&image, b"/", SHELL).expect("sh through two links");
        assert_eq!(entry.path(), b"usr/bin/busybox");
        assert!(lookup(&image, b"/work", b"../bin/sh").is_some());
        assert_eq!(find_program(&image, b"/", b"/bin", b"sh"), Ok(()));
        assert_eq!(
            find_program(&image, b"/", b"/bin", b"nothing"),
            Err(NotStarted::NotFound)
        );
        assert_eq!(
            find_program(&image, b"/", b"/bin", b"plain"),
            Err(NotStarted::NotAllowed)
        );
        assert_eq!(
            find_program(&image, b"/", b"/bin", b"/nonexistent/program"),
            Err(NotStarted::NotFound)
        );
        assert_eq!(
            find_program(&image, b"/", b"/bin", b"work"),
            Err(NotStarted::NotFound)
        );
        assert_eq!(find_program(&image, b"/usr", b"", b"bin/sh"), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_loop_is_not_found() {
        let (_dir, mapped) = image(|root| {
            std::os::unix::fs::symlink("b", root.join("a")).unwrap();
            std::os::unix::fs::symlink("a", root.join("b")).unwrap();
        });
        assert!(lookup(&mapped.image(), b"/", b"/a").is_none());
    }

    #[test]
    fn the_shell_line_quotes_every_value_and_refuses_a_name_a_shell_cannot_set() {
        let env = [(b"A".to_vec(), b"it's $HOME".to_vec())];
        let line = shell_line(&env, b"/work dir", ErrorStream::Apart).unwrap();
        let text = String::from_utf8(line).unwrap();
        assert!(text.starts_with("exec 2>/.ampoule-belljar-stderr"));
        let kept = shell_line(&env, b"/work dir", ErrorStream::WithOutput).unwrap();
        let kept = String::from_utf8(kept).unwrap();
        assert!(kept.starts_with("export HOME="), "{kept}");
        assert_eq!(
            text.split_once("export HOME=").unwrap().1,
            kept.split_once("export HOME=").unwrap().1
        );
        assert!(text.contains("export A='it'\\''s $HOME'"), "{text}");
        assert!(text.contains("cd '/work dir'"), "{text}");
        assert!(text.ends_with("exec \"$@\""));
        assert_eq!(
            shell_line(
                &[(b"A-B".to_vec(), b"x".to_vec())],
                b"/",
                ErrorStream::Apart
            ),
            Err(NotStarted::Other)
        );
        assert_eq!(
            path_of(&[(b"PATH".to_vec(), b"/x".to_vec())]),
            b"/x".to_vec()
        );
        assert_eq!(path_of(&[]), DEFAULT_PATH.as_bytes().to_vec());
    }
}

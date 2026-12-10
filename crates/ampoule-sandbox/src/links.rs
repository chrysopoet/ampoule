//! Making a symbolic link, the same way on every system (ADR 0080).

use std::io;
use std::path::Path;

/// Makes a symbolic link at `link` that points to `target`, as written. On Windows the link is a
/// folder link when its target is a folder, and a file link otherwise, which Windows needs to know.
/// A system that refuses the link (on Windows, an account without the right to make one) returns
/// its error: nothing is skipped.
#[cfg(unix)]
pub fn make_symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// See the Unix version. A relative target is looked up beside the link, where Windows looks.
#[cfg(windows)]
pub fn make_symlink(target: &Path, link: &Path) -> io::Result<()> {
    let beside = link.parent().map(|parent| parent.join(target));
    if beside.is_some_and(|path| path.is_dir()) {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[cfg(not(any(unix, windows)))]
pub fn make_symlink(_target: &Path, _link: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::make_symlink;
    #[cfg(unix)]
    use std::fs;

    /// ADR 0080: a file link and a folder link are made where a system allows them, and read back
    /// with the target as written. Before the Windows branch existed this failed on Windows.
    /// Unix only: Wine reports a link made with `symlink_file` as created, but it is not on disk
    /// (proof: `/tmp/xc-link`, 2026-12-10), so the Windows branch cannot be checked there.
    #[cfg(unix)]
    #[test]
    fn a_file_link_and_a_folder_link_are_made_and_read_back() {
        let root = std::env::temp_dir().join(format!("ampoule-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("dir")).unwrap();
        fs::write(root.join("file.txt"), "x").unwrap();
        make_symlink(std::path::Path::new("file.txt"), &root.join("file-link")).unwrap();
        make_symlink(std::path::Path::new("dir"), &root.join("dir-link")).unwrap();
        assert_eq!(
            fs::read_link(root.join("file-link")).unwrap(),
            std::path::Path::new("file.txt")
        );
        assert_eq!(
            fs::read_link(root.join("dir-link")).unwrap(),
            std::path::Path::new("dir")
        );
        assert_eq!(fs::read_to_string(root.join("file-link")).unwrap(), "x");
        fs::remove_dir_all(&root).unwrap();
    }
}

/// Whether a path written as text is absolute by the product's own rule, the same on every system
/// (ADR 0077, ADR 0080): it begins with `/`, or with a drive letter, `C:\` or `C:/`. The host's
/// rule is not used, because on Windows `/usr/lib` is not absolute to `Path::is_absolute`, and a
/// pack's link to it must mean the same there.
pub fn is_absolute_text(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    text.starts_with('/') || drive
}

#[cfg(test)]
mod absolute_text_tests {
    use super::is_absolute_text;

    /// ADR 0077, ADR 0080: the same answer on every system.
    #[test]
    fn an_absolute_path_is_one_by_the_products_rule_on_every_system() {
        for text in ["/usr/lib", r"C:\data", "C:/data"] {
            assert!(is_absolute_text(text), "{text} is absolute");
        }
        for text in ["usr/lib", "./x", "C:data", "C", ""] {
            assert!(!is_absolute_text(text), "{text} is relative");
        }
    }
}

//! poet-sandbox's scripts for the userland's compiler. The userland is Wolfi's packages installed as a
//! root, and a guest mounts it at `/toolchains/userland`, so its compiler needs two things there:
//! `--sysroot` finds the C library's headers and files in the pack, and `LD_LIBRARY_PATH` lets the
//! compiler's own programs (`cc1`, `ld`, `as`) find the libraries they are linked against. The
//! variable is set for that call only, so what the compiler builds does not inherit it, and the
//! caller's own library path is kept. The scripts are written into the pack's disk image, after
//! potion's tree is checked against its digest, in [`BIN`]; the pack's own `usr/bin` is not put on
//! `PATH`, since its programs need the userland's libraries.

use std::fs;
use std::io;
use std::path::Path;

/// The folder of the scripts, relative to the pack's root.
pub(crate) const BIN: &str = ".poet-sandbox/bin";

/// A compiler: the sysroot and the library path.
fn compiler(pack: &str, driver: &str) -> String {
    format!(
        "#!/bin/sh\nLD_LIBRARY_PATH={pack}/usr/lib${{LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}} exec {pack}/usr/bin/{driver} --sysroot={pack} \"$@\"\n"
    )
}

/// A tool that is no compiler (`ar`, `ranlib`): the library path, and no sysroot.
fn binutil(pack: &str, tool: &str) -> String {
    format!(
        "#!/bin/sh\nLD_LIBRARY_PATH={pack}/usr/lib${{LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}} exec {pack}/usr/bin/{tool} \"$@\"\n"
    )
}

/// The scripts of a userland mounted at `pack`, by name.
pub(crate) fn scripts(pack: &str) -> Vec<(&'static str, String)> {
    vec![
        ("cc", compiler(pack, "gcc")),
        ("gcc", compiler(pack, "gcc")),
        ("c++", compiler(pack, "g++")),
        ("g++", compiler(pack, "g++")),
        ("ar", binutil(pack, "ar")),
        ("ranlib", binutil(pack, "ranlib")),
    ]
}

/// Writes the scripts of a userland mounted at `pack` into `tree`, executable.
pub(crate) fn write(tree: &Path, pack: &str) -> io::Result<()> {
    let bin = tree.join(BIN);
    fs::create_dir_all(&bin)?;
    for (name, text) in scripts(pack) {
        let path = bin.join(name);
        fs::write(&path, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compiler_sets_the_sysroot_and_the_library_path_and_a_binutil_no_sysroot() {
        let all = scripts("/toolchains/userland");
        let get = |name: &str| all.iter().find(|(n, _)| *n == name).unwrap().1.clone();
        let cc = get("cc");
        assert!(cc.starts_with("#!/bin/sh\n"));
        assert!(cc.contains(
            "exec /toolchains/userland/usr/bin/gcc --sysroot=/toolchains/userland \"$@\""
        ));
        assert!(cc.contains(
            "LD_LIBRARY_PATH=/toolchains/userland/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
        ));
        assert!(get("c++").contains("/usr/bin/g++ --sysroot=/toolchains/userland"));
        let ar = get("ar");
        assert!(ar.contains("exec /toolchains/userland/usr/bin/ar \"$@\""));
        assert!(!ar.contains("--sysroot"));
        let names: Vec<&str> = all.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["cc", "gcc", "c++", "g++", "ar", "ranlib"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_scripts_are_written_executable_in_their_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "/toolchains/userland").unwrap();
        let cc = dir.path().join(".poet-sandbox/bin/cc");
        assert_eq!(
            fs::metadata(&cc).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
}

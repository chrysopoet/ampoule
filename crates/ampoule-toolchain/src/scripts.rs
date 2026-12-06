//! The scripts a pack's catalog can name (ADR 0031): small programs the store writes into a pack
//! after its parts, covered by its tree digest. `{pack}` stands for the folder the pack is mounted
//! at in the guest.

/// A compiler of the gcc pack (ADR 0045), as a script. The pack is Wolfi's packages unpacked at the
/// place they are mounted, so the compiler needs two things where it is: `--sysroot` finds the C
/// library's headers and files in the pack, and `LD_LIBRARY_PATH` lets the compiler's own programs
/// (`cc1`, `ld`, `as`) find the libraries they are linked against. The variable is set for this call
/// only, so what the compiler builds does not inherit it.
macro_rules! compiler {
    ($driver:literal) => {
        concat!(
            "#!/bin/sh\nLD_LIBRARY_PATH={pack}/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH} exec {pack}/usr/bin/",
            $driver,
            " --sysroot={pack} \"$@\"\n"
        )
    };
}

/// A tool of the gcc pack that is no compiler (`ar`, `ranlib`): it needs the library path, and no
/// sysroot.
macro_rules! binutil {
    ($tool:literal) => {
        concat!(
            "#!/bin/sh\nLD_LIBRARY_PATH={pack}/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH} exec {pack}/usr/bin/",
            $tool,
            " \"$@\"\n"
        )
    };
}

/// The scripts, by name.
const SCRIPTS: &[(&str, &str)] = &[
    ("gcc-cc", compiler!("gcc")),
    ("gcc-gcc", compiler!("gcc")),
    ("gcc-c++", compiler!("g++")),
    ("gcc-g++", compiler!("g++")),
    ("gcc-ar", binutil!("ar")),
    ("gcc-ranlib", binutil!("ranlib")),
];

/// The text of the script `name` for a pack mounted at `pack`, or `None` for a name no script has.
pub(crate) fn script(name: &str, pack: &str) -> Option<String> {
    SCRIPTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| text.replace("{pack}", pack))
}

/// Whether a script of this name exists.
pub(crate) fn known(name: &str) -> bool {
    SCRIPTS.iter().any(|(n, _)| *n == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compiler_script_names_the_pack_and_sets_the_sysroot_and_the_library_path() {
        let cc = script("gcc-cc", "/toolchains/gcc").unwrap();
        assert!(cc.starts_with("#!/bin/sh\n"));
        assert!(cc.contains("exec /toolchains/gcc/usr/bin/gcc --sysroot=/toolchains/gcc \"$@\""));
        assert!(cc.contains("LD_LIBRARY_PATH=/toolchains/gcc/usr/lib"));
        assert!(
            cc.contains("${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"),
            "the caller's own library path is kept"
        );
        let cxx = script("gcc-c++", "/toolchains/gcc").unwrap();
        assert!(cxx.contains("/usr/bin/g++ --sysroot=/toolchains/gcc"));
    }

    #[test]
    fn a_binutil_script_sets_the_library_path_and_no_sysroot() {
        let ar = script("gcc-ar", "/toolchains/gcc").unwrap();
        assert!(ar.contains("exec /toolchains/gcc/usr/bin/ar \"$@\""));
        assert!(!ar.contains("--sysroot"));
    }

    #[test]
    fn only_the_gcc_scripts_exist_and_the_zig_ones_do_not() {
        for name in [
            "gcc-cc",
            "gcc-gcc",
            "gcc-c++",
            "gcc-g++",
            "gcc-ar",
            "gcc-ranlib",
        ] {
            assert!(known(name), "{name}");
        }
        for name in ["zig-cc", "zig", "nothing"] {
            assert!(!known(name), "{name}");
            assert!(script(name, "/x").is_none());
        }
    }
}

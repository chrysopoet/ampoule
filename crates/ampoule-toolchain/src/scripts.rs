//! The scripts a pack's catalog can name (ADR 0031): small programs the store writes into a pack
//! after its parts, covered by its tree digest. `{pack}` stands for the folder the pack is mounted
//! at in the guest.

/// The scripts, by name.
const SCRIPTS: &[(&str, &str)] = &[
    (
        "zig-cc",
        "#!/bin/sh\n# zig cc as cc, for the guest. Drops what zig does not take, as cargo-zigbuild does: a target name of rustc's form, and a linker flag.\nfor a; do\n    shift\n    case $a in\n        -Wl,--fix-cortex-a53-843419 | --target=*) ;;\n        -lgcc_s) set -- \"$@\" -lunwind ;;\n        *) set -- \"$@\" \"$a\" ;;\n    esac\ndone\nexec {pack}/zig cc \"$@\"\n",
    ),
    (
        "zig-c++",
        "#!/bin/sh\n# zig c++ as c++, for the guest. Drops what zig does not take, as cargo-zigbuild does: a target name of rustc's form, and a linker flag.\nfor a; do\n    shift\n    case $a in\n        -Wl,--fix-cortex-a53-843419 | --target=*) ;;\n        -lgcc_s) set -- \"$@\" -lunwind ;;\n        *) set -- \"$@\" \"$a\" ;;\n    esac\ndone\nexec {pack}/zig c++ \"$@\"\n",
    ),
    ("zig-ar", "#!/bin/sh\nexec {pack}/zig ar \"$@\"\n"),
    ("zig-ranlib", "#!/bin/sh\nexec {pack}/zig ranlib \"$@\"\n"),
    ("zig", "#!/bin/sh\nexec {pack}/zig \"$@\"\n"),
    // The harness pack (ADR 0038): Crush's archive has its binary at the top, not in `bin`.
    ("crush", "#!/bin/sh\nexec {pack}/crush \"$@\"\n"),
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
    fn a_script_names_the_pack_it_is_in() {
        let cc = script("zig-cc", "/toolchains/zig").unwrap();
        assert!(cc.starts_with("#!/bin/sh\n"));
        assert!(cc.contains("exec /toolchains/zig/zig cc \"$@\""));
        assert!(cc.contains("-lunwind"));
        assert!(
            cc.contains("--target=*) ;;"),
            "a rustc target name is dropped"
        );
        assert!(script("nothing", "/x").is_none());
    }
}

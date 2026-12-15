//! The dependency rule of the architecture principles: dependencies point inward, and no crate
//! depends on a crate it must not know. Read from each crate's manifest, so the rule is checked on
//! every test run.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// The ampoule, sequester, touchmark, spile, carboy and belljar crates each crate may depend on in its normal
/// `[dependencies]` section. sequester is the supervisor, another product: its core is a
/// port every crate may use, and its process adapter is taken only where programs are started for
/// real. touchmark signs records, another product: only the receipt takes it. spile holds
/// the network rules and the relay, another product: its core is a port every crate may use,
/// as sequester's is, its relay is taken only by `ampoule-relay`, and its parser of the policy's
/// network section only by `ampoule-policy`. carboy reads folders, another product: its walk lists
/// the workspace's folders, its digest checks the guest image (ADRs 494k and cz6e), and its image
/// and sidecar are the disks (ADR m8p3), so only those three adapters take it. belljar runs a program in a process VM, another product: only the
/// belljar tier takes it, with carboy's image and layer (ADR nbn5). The form of a layer's upper
/// folder is one crate, read by the layer workspace and read and written by the belljar tier.
fn allowed(crate_name: &str) -> &'static [&'static str] {
    match crate_name {
        "ampoule-testkit" => &[
            "sequester",
            "sequester-testkit",
            "ampoule-sandbox",
            "ampoule-secrets",
            "ampoule-image",
        ],
        // The core of the sandbox knows no adapter, and an adapter knows only the core.
        "ampoule-sandbox" => &["sequester", "spile"],
        "ampoule-clone" => &["ampoule-sandbox", "ampoule-upper", "carboy", "carboy-walk"],
        "ampoule-upper" => &[],
        "ampoule-wire" => &[],
        "ampoule-agent" => &["ampoule-wire"],
        // ADR 34ff: the typed channel frames as the wire does, and knows nothing else, so a program
        // in a guest links it alone.
        "ampoule-channel" => &["ampoule-wire"],
        "ampoule-krun" => &["sequester", "ampoule-sandbox", "ampoule-wire"],
        // ADR nbn5: the belljar tier, an adapter of the machine port beside the microVM's.
        "ampoule-belljar" => &[
            "sequester",
            "ampoule-sandbox",
            "ampoule-upper",
            "ampoule-wire",
            "belljar",
            "belljar-hvf",
            "carboy",
            "carboy-fs",
            "carboy-walk",
        ],
        // The adapter of the core's `Egress` port, over spile's relay.
        "ampoule-relay" => &["ampoule-sandbox", "spile-relay"],
        // The image's digest, the adapter of the core's `Images` port, and the image's fetch.
        "ampoule-image" => &["ampoule-sandbox", "carboy", "carboy-walk"],
        // The native sandbox on macOS starts every process through the supervisor's port.
        "ampoule-appsandbox" => &["sequester", "ampoule-sandbox"],
        // The native sandbox on Linux, the same shape as on macOS.
        "ampoule-landlock" => &["sequester", "ampoule-sandbox"],
        // The receipt's form, a library over the core, signed through touchmark.
        "ampoule-receipt" => &[
            "sequester",
            "ampoule-sandbox",
            "ampoule-secrets",
            "touchmark",
            "touchmark-aws-lc",
        ],
        // The secret store's port knows nothing; each system's store is an adapter of it.
        "ampoule-secrets" => &[],
        "ampoule-keychain" => &["ampoule-secrets"],
        // A stand-in for a product that depends on ampoule: its tests do the using.
        "ampoule-consumer" => &[],
        // The command composes the adapters and the libraries; it holds no rule of its own.
        "ampoule-data" => &[],
        // The policy file; its network section is read by spile's parser.
        "ampoule-policy" => &["ampoule-sandbox", "ampoule-potion", "spile-toml"],
        // Toolchain packs from potion's installers, kept as disk images (ADR cz6e).
        "ampoule-potion" => &["ampoule-sandbox"],
        // The adapter of the image's `Download` port.
        "ampoule-download" => &["ampoule-image"],
        // The adapter of the core's `DiskWriter` port: a carboy image and its EROFS sidecar.
        "ampoule-carboy" => &[
            "ampoule-sandbox",
            "carboy",
            "carboy-walk",
            "carboy-fs",
            "carboy-erofs",
        ],
        // The VM sandbox's composition is a library, and the command calls it; the command
        // uses no adapter of the VM sandbox itself.
        "ampoule-vm" => &[
            "ampoule-sandbox",
            "ampoule-policy",
            "ampoule-data",
            "ampoule-receipt",
            "ampoule-secrets",
            "ampoule-keychain",
            "ampoule-potion",
            "sequester-process",
            "ampoule-agent",
            "ampoule-clone",
            "ampoule-krun",
            "ampoule-belljar",
            "ampoule-relay",
            "ampoule-image",
            "ampoule-download",
            "ampoule-carboy",
            "ampoule-channel",
        ],
        // ADR 34ff: potion's install world on the VM sandbox; an adapter of the composition, and no
        // command.
        "ampoule-install" => &[
            "ampoule-sandbox",
            "ampoule-policy",
            "ampoule-data",
            "ampoule-vm",
        ],
        "ampoule-cli" => &[
            "sequester",
            "sequester-process",
            "ampoule-sandbox",
            "ampoule-policy",
            "ampoule-data",
            "ampoule-vm",
            "ampoule-appsandbox",
            "ampoule-landlock",
            "ampoule-receipt",
            "ampoule-secrets",
            "ampoule-potion",
            "ampoule-install",
        ],
        other => panic!("crate '{other}' has no dependency rule; add one with its ADR"),
    }
}

/// The ampoule, sequester, touchmark, spile, carboy and belljar crates named in a manifest's normal
/// dependencies (not dev-dependencies).
fn normal_dependencies(manifest: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut in_normal = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            // A dependency for one system is still a dependency.
            in_normal = line == "[dependencies]"
                || (line.starts_with("[target.") && line.ends_with(".dependencies]"));
            continue;
        }
        if in_normal {
            let name = line.split(['=', '.', ' ']).next().unwrap_or("").trim();
            if name.starts_with("ampoule")
                || name.starts_with("sequester")
                || name.starts_with("touchmark")
                || name.starts_with("spile")
                || name.starts_with("carboy")
                || name.starts_with("belljar")
            {
                found.insert(name.to_string());
            }
        }
    }
    found
}

#[test]
fn every_ampoule_crate_depends_only_on_its_allowed_crates() {
    let crates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut checked = 0;
    for entry in fs::read_dir(&crates_dir).expect("read crates/") {
        let dir = entry.expect("crate directory").path();
        let manifest_path = dir.join("Cargo.toml");
        if !manifest_path.exists() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let manifest = fs::read_to_string(&manifest_path).expect("read manifest");
        let expected: BTreeSet<String> = allowed(&name).iter().map(|s| s.to_string()).collect();
        assert_eq!(
            normal_dependencies(&manifest),
            expected,
            "{name} depends on crates its rule does not allow"
        );
        checked += 1;
    }
    assert_eq!(checked, 25, "every crate in crates/ must have a rule");
}

/// Whether a source file uses `unsafe` code, as a block, a function or an implementation.
fn uses_unsafe(source: &str) -> bool {
    source
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with("//"))
        .any(|line| {
            line.contains("unsafe {") || line.contains("unsafe fn") || line.contains("unsafe impl")
        })
}

/// ADR cz6e: only the platform adapters have `unsafe` code.
#[test]
fn only_the_platform_adapters_have_unsafe_code() {
    let crates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for entry in fs::read_dir(&crates_dir).expect("read crates/") {
        let dir = entry.expect("crate directory").path();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(sources) = fs::read_dir(dir.join("src")) else {
            continue;
        };
        for source in sources {
            let path = source.expect("source file").path();
            let text = fs::read_to_string(&path).unwrap_or_default();
            if !matches!(
                name.as_str(),
                // The Keychain adapter reads the user's record to find the login keychain, the
                // belljar tier maps a run's layer file (ADR nbn5), and the upper folder's form
                // reads and writes extended attributes, which the clone's copies did before it.
                "ampoule-clone"
                    | "ampoule-upper"
                    | "ampoule-agent"
                    | "ampoule-krun"
                    | "ampoule-keychain"
                    | "ampoule-belljar"
            ) {
                assert!(!uses_unsafe(&text), "{} has unsafe code", path.display());
            }
        }
    }
}

/// ADR cz6e: the toolchain catalog is gone. Every pack is potion's, built by its installer in the
/// install world, so no crate, manifest or catalog file of ampoule's own toolchains is left.
#[test]
fn no_toolchain_catalog_is_left() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(!root.join("crates/ampoule-toolchain").exists());
    assert!(!root.join("toolchains/catalog").exists());
    assert!(!root.join("toolchains").exists());
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read the workspace");
    assert!(!workspace.contains("ampoule-toolchain"));
    for entry in fs::read_dir(root.join("crates")).expect("read crates/") {
        let manifest = entry.expect("crate directory").path().join("Cargo.toml");
        if let Ok(text) = fs::read_to_string(&manifest) {
            assert!(
                !text.contains("ampoule-toolchain"),
                "{} names the catalog's crate",
                manifest.display()
            );
        }
    }
}

/// ADRs 494k and cz6e: ampoule has no walk or tree digest of its own. The workspace's folders are
/// listed by carboy's walk and the guest image is checked by carboy's digest, so no crate of a walk
/// is left and no manifest names one.
#[test]
fn no_walk_or_tree_digest_of_ampoules_own_is_left() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(!root.join("crates/ampoule-walk").exists());
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read the workspace");
    assert!(!workspace.contains("ampoule-walk"));
    for entry in fs::read_dir(root.join("crates")).expect("read crates/") {
        let dir = entry.expect("crate directory").path();
        if let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) {
            assert!(
                !text.contains("ampoule-walk"),
                "{} names the walk's crate",
                dir.display()
            );
        }
    }
    let image = fs::read_to_string(root.join("crates/ampoule-image/src/lib.rs"))
        .expect("read the image adapter");
    assert!(!image.contains("ampoule-tree-digest-1"));
    assert!(image.contains("carboy::build::snapshot"));
}

/// ADR m8p3: a read-only grant or a pack is a carboy image and its sidecar, so ampoule has no erofs
/// writer of its own: no crate of one is left, no manifest names one, and the lock holds no erofs
/// library.
#[test]
fn no_erofs_writer_is_left() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(!root.join("crates/ampoule-erofs").exists());
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read the workspace");
    assert!(!workspace.contains("ampoule-erofs"));
    for entry in fs::read_dir(root.join("crates")).expect("read crates/") {
        let dir = entry.expect("crate directory").path();
        if let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) {
            for name in ["ampoule-erofs", "rust-fs-erofs"] {
                assert!(!text.contains(name), "{} names {name}", dir.display());
            }
        }
    }
    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("read the lock");
    assert!(!lock.contains("name = \"rust-fs-erofs\""));
}

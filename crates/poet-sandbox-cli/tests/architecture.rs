//! The dependency rule of the architecture principles: dependencies point inward, and no crate
//! depends on a crate it must not know. Read from each crate's manifest, so the rule is checked on
//! every test run.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

#[test]
fn each_crate_inherits_workspace_lints() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for entry in fs::read_dir(crates).expect("read crates/") {
        let path = entry.expect("crate directory").path().join("Cargo.toml");
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read manifest");
        let manifest: toml::Table = toml::from_str(&text).expect("parse manifest");
        let inherits = manifest
            .get("lints")
            .and_then(|lints| lints.get("workspace"))
            .and_then(toml::Value::as_bool);
        assert_eq!(inherits, Some(true), "check [lints] in {}", path.display());
    }
}

/// The ampoule, sequester, touchmark, spile, carboy and belljar crates each crate may depend on in
/// its normal `[dependencies]` section. sequester is the supervisor, another product: its core is a
/// port every crate may use, and its process adapter is taken only where programs are started for
/// real. touchmark signs records, another product: only the receipt takes it. spile holds
/// the network rules and the relay, another product: its core is a port every crate may use,
/// as sequester's is, its relay is taken only by `ampoule-relay`, and its parser of the policy's
/// network section only by `ampoule-policy`. carboy reads folders, another product: its walk lists
/// the workspace's folders (ADR 494k), and its image and sidecar are the disks (ADR m8p3), so only
/// those adapters take it. belljar runs a program in a process VM, another product: only the
/// machine of the VM sandbox takes it, with carboy's image and layer (ADR nbn5). The form of a
/// layer's upper folder is one crate, read by the layer workspace and read and written by the
/// machine.
fn allowed(crate_name: &str) -> &'static [&'static str] {
    match crate_name {
        "poet-sandbox-testkit" => &[
            "poet-proc",
            "poet-proc-testkit",
            "poet-sandbox",
            "poet-sandbox-secrets",
            "poet-sandbox-packs",
        ],
        // The core of the sandbox knows no adapter, and an adapter knows only the core.
        "poet-sandbox" => &["poet-proc", "poet-proxy"],
        "poet-sandbox-clone" => &[
            "poet-sandbox",
            "poet-sandbox-upper",
            "poet-vm-image",
            "poet-vm-layer",
        ],
        "poet-sandbox-upper" => &[],
        "poet-sandbox-wire" => &[],
        // ADR 34ff: the typed channel frames as the wire does, and knows nothing else, so a program
        // in a guest links it alone.
        "poet-sandbox-channel" => &["poet-sandbox-wire"],
        // ADR nbn5: the machine of the VM sandbox, an adapter of the machine port.
        "poet-sandbox-engine" => &[
            "poet-proc",
            "poet-sandbox",
            "poet-sandbox-upper",
            "poet-sandbox-wire",
            "poet-vm",
            "poet-vm-hvf",
            "poet-vm-image",
            "poet-vm-layer",
        ],
        // The adapter of the core's `Egress` port, over poet-proxy's relay.
        "poet-sandbox-relay" => &["poet-sandbox", "poet-proxy-relay"],
        // The native sandbox on macOS starts every process through the supervisor's port.
        "poet-sandbox-appsandbox" => &["poet-proc", "poet-sandbox"],
        // The native sandbox on Linux, the same shape as on macOS.
        "poet-sandbox-landlock" => &["poet-proc", "poet-sandbox"],
        // The receipt's form, a library over the core, signed through poet-seal.
        "poet-sandbox-receipt" => &[
            "poet-proc",
            "poet-sandbox",
            "poet-sandbox-secrets",
            "poet-seal",
            "poet-seal-aws-lc",
        ],
        // The secret store's port knows nothing; each system's store is an adapter of it.
        "poet-sandbox-secrets" => &[],
        "poet-sandbox-keychain" => &["poet-sandbox-secrets"],
        // A stand-in for a product that depends on poet-sandbox: its tests do the using.
        "poet-sandbox-consumer" => &[],
        // The command composes the adapters and the libraries; it holds no rule of its own.
        "poet-sandbox-data" => &[
            "poet-workspace",
            "poet-workspace-fs",
            "poet-workspace-prompt",
        ],
        // The policy file; its network section is read by poet-proxy's parser.
        "poet-sandbox-policy" => &["poet-sandbox", "poet-sandbox-packs", "poet-proxy-toml"],
        // Toolchain packs consolidated into poet-sandbox-packs, kept as disk images (ADRs cz6e, ku5f).
        "poet-sandbox-packs" => &["poet-sandbox", "poet-vm-image", "poet-vm-layer"],
        // Bootstrap fetch over HTTPS, implementing poet-sandbox-packs' Fetch port.
        "poet-sandbox-download" => &["poet-sandbox-packs"],
        // The adapter of the core's `DiskWriter` port: a poet-vm image and its EROFS sidecar.
        "poet-sandbox-image" => &[
            "poet-sandbox",
            "poet-vm-image",
            "poet-vm-layer",
            "poet-vm-erofs",
        ],
        // The VM sandbox's composition is a library, and the command calls it; the command
        // uses no adapter of the VM sandbox itself.
        "poet-sandbox-vm" => &[
            "poet-sandbox",
            "poet-sandbox-policy",
            "poet-sandbox-data",
            "poet-sandbox-receipt",
            "poet-sandbox-secrets",
            "poet-sandbox-keychain",
            "poet-sandbox-packs",
            "poet-proc-process",
            "poet-sandbox-clone",
            "poet-sandbox-engine",
            "poet-sandbox-relay",
            "poet-sandbox-download",
            "poet-sandbox-image",
            "poet-sandbox-channel",
        ],
        // ADR 34ff: the pack install world on the VM sandbox; an adapter of the composition, and no
        // command.
        "poet-sandbox-install" => &[
            "poet-sandbox",
            "poet-sandbox-policy",
            "poet-sandbox-data",
            "poet-sandbox-vm",
            "poet-sandbox-packs",
        ],
        // ADR xrt9: coding-agent PreToolUse hook, compound shell runner, multi-language seeds and
        // MCP server; operates on poet-sandbox through its public CLI boundary, so it takes no internal
        // poet-sandbox crate.
        "poet-sandbox-hook" => &[],
        "poet-sandbox-cli" => &[
            "poet-proc",
            "poet-proc-process",
            "poet-sandbox",
            "poet-sandbox-policy",
            "poet-sandbox-data",
            "poet-sandbox-vm",
            "poet-sandbox-appsandbox",
            "poet-sandbox-landlock",
            "poet-sandbox-receipt",
            "poet-sandbox-secrets",
            "poet-sandbox-packs",
            "poet-sandbox-install",
            "poet-sandbox-hook",
        ],
        other => panic!("crate '{other}' has no dependency rule; add one with its ADR"),
    }
}

/// The poet-sandbox, poet-proc, poet-seal, poet-proxy, poet-workspace and poet-vm crates named in a
/// manifest's normal dependencies (not dev-dependencies).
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
            if name.starts_with("poet-")
                || name.starts_with("ampoule")
                || name.starts_with("sequester")
                || name.starts_with("touchmark")
                || name.starts_with("spile")
                || name.starts_with("carboy")
                || name.starts_with("belljar")
                || name.starts_with("potion")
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
    assert_eq!(checked, 23, "every crate in crates/ must have a rule");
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
                // machine maps a run's layer file (ADR nbn5), and the upper folder's form
                // reads and writes extended attributes, which the clone's copies did before it.
                "poet-sandbox-clone"
                    | "poet-sandbox-upper"
                    | "poet-sandbox-keychain"
                    | "poet-sandbox-engine"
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

/// ADR 494k: ampoule has no walk or tree digest of its own. The workspace's folders are listed by
/// carboy's walk, so no crate of a walk is left, no manifest names one, and no source writes the
/// old tree digest's form.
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
        for source in fs::read_dir(dir.join("src")).into_iter().flatten() {
            let text = fs::read_to_string(source.unwrap().path()).unwrap_or_default();
            assert!(!text.contains("ampoule-tree-digest-1"));
        }
    }
}

/// ADR kk9u: the microVM and its guest image are gone. The VM sandbox has one machine, belljar's,
/// over potion's userland pack, so no guest image, libkrun build, microVM runner, guest agent or
/// image adapter is left, and neither the workspace nor a manifest names one.
#[test]
fn no_guest_image_or_microvm_is_left() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for gone in ["image", "libkrun"] {
        assert!(!root.join(gone).exists(), "{gone}/ is left");
    }
    let crates = ["ampoule-krun", "ampoule-agent", "ampoule-image"];
    let workspace = fs::read_to_string(root.join("Cargo.toml")).expect("read the workspace");
    for name in crates {
        assert!(!root.join("crates").join(name).exists(), "{name} is left");
        assert!(!workspace.contains(name), "the workspace names {name}");
    }
    for entry in fs::read_dir(root.join("crates")).expect("read crates/") {
        let dir = entry.expect("crate directory").path();
        if let Ok(text) = fs::read_to_string(dir.join("Cargo.toml")) {
            for name in crates.iter().chain(&["krun", "libkrun"]) {
                assert!(
                    !text.contains(&format!("{name} ")) && !text.contains(&format!("\"{name}\"")),
                    "{} names {name}",
                    dir.display()
                );
            }
        }
    }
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

/// ADR ku5f: toolchain packs live inside `crates/ampoule-packs`, external `potion` and `carboy`
/// dependencies are retired, and no manifest uses `../../` relative sibling path dependencies.
#[test]
fn no_potion_or_carboy_or_sibling_path_dependencies_are_left() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(!root.join("crates/ampoule-potion").exists());
    assert!(root.join("crates/poet-sandbox-packs/Cargo.toml").is_file());

    let mut manifests = vec![root.join("Cargo.toml")];
    for entry in fs::read_dir(root.join("crates")).expect("read crates/") {
        let manifest = entry.expect("crate directory").path().join("Cargo.toml");
        if manifest.is_file() {
            manifests.push(manifest);
        }
    }

    for manifest_path in manifests {
        let text = fs::read_to_string(&manifest_path).expect("read manifest");
        assert!(
            !text.contains("ampoule-potion"),
            "{} still names ampoule-potion",
            manifest_path.display()
        );
        assert!(
            !text.contains("../../"),
            "{} still has a sibling path dependency",
            manifest_path.display()
        );
        let parsed: toml::Table = toml::from_str(&text).expect("parse manifest");
        let check_deps = |table: &toml::Table, section: &str| {
            for (dep, spec) in table {
                assert!(
                    dep != "potion"
                        && !dep.starts_with("potion-")
                        && dep != "carboy"
                        && !dep.starts_with("carboy-"),
                    "{} [{section}] depends on retired crate {dep}",
                    manifest_path.display()
                );
                if let Some(path) = spec.get("path").and_then(toml::Value::as_str) {
                    assert!(
                        !path.contains("../../"),
                        "{} [{section}] {dep} uses sibling path {path}",
                        manifest_path.display()
                    );
                }
            }
        };
        for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
            if let Some(table) = parsed.get(section).and_then(toml::Value::as_table) {
                check_deps(table, section);
            }
        }
        if let Some(workspace) = parsed.get("workspace").and_then(toml::Value::as_table) {
            if let Some(table) = workspace
                .get("dependencies")
                .and_then(toml::Value::as_table)
            {
                check_deps(table, "workspace.dependencies");
            }
        }
        if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
            for (target, cfg) in targets {
                let Some(cfg) = cfg.as_table() else {
                    continue;
                };
                for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(table) = cfg.get(section).and_then(toml::Value::as_table) {
                        check_deps(table, &format!("target.{target}.{section}"));
                    }
                }
            }
        }
    }

    let lock = fs::read_to_string(root.join("Cargo.lock")).expect("read the lock");
    for retired in [
        "name = \"ampoule-potion\"",
        "name = \"potion\"",
        "name = \"potion-",
        "name = \"carboy\"",
        "name = \"carboy-",
    ] {
        assert!(!lock.contains(retired), "Cargo.lock still holds {retired}");
    }
}

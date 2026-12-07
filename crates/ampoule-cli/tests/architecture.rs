//! The dependency rule of the architecture principles: dependencies point inward, and no crate
//! depends on a crate it must not know. Read from each crate's manifest, so the rule is checked on
//! every test run.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

/// The ampoule crates each crate may depend on in its normal `[dependencies]` section.
fn allowed(crate_name: &str) -> &'static [&'static str] {
    match crate_name {
        "ampoule" => &[],
        "ampoule-process" => &["ampoule"],
        "ampoule-testkit" => &["ampoule", "ampoule-sandbox", "ampoule-toolchain"],
        // ADR 0005: the core of the sandbox knows no adapter, and an adapter knows only the core.
        "ampoule-sandbox" => &["ampoule"],
        "ampoule-clone" => &["ampoule-sandbox", "ampoule-walk"],
        "ampoule-walk" => &[],
        "ampoule-wire" => &[],
        "ampoule-agent" => &["ampoule-wire"],
        "ampoule-krun" => &["ampoule", "ampoule-sandbox", "ampoule-wire"],
        "ampoule-relay" => &["ampoule-sandbox"],
        // ADR 0011: the image's digest, the adapter of the core's `Images` port.
        "ampoule-image" => &["ampoule-sandbox", "ampoule-walk"],
        // ADR 0017: the native sandbox on macOS starts every process through the supervisor's port.
        "ampoule-appsandbox" => &["ampoule", "ampoule-sandbox"],
        // ADR 0018: the native sandbox on Linux, the same shape as on macOS.
        "ampoule-landlock" => &["ampoule", "ampoule-sandbox"],
        // ADR 0019: the receipt's form and signature, a library over the core.
        "ampoule-receipt" => &["ampoule", "ampoule-sandbox"],
        // A stand-in for a product that depends on ampoule: its tests do the using.
        "ampoule-consumer" => &[],
        // ADR 0009: the command composes the adapters and the libraries; it holds no rule of its own.
        "ampoule-data" => &[],
        "ampoule-policy" => &["ampoule-sandbox", "ampoule-toolchain"],
        "ampoule-toolchain" => &["ampoule-sandbox", "ampoule-image"],
        "ampoule-download" => &["ampoule-toolchain"],
        // ADR 0043: the adapter of the core's `DiskWriter` port, on the library of an erofs writer.
        "ampoule-erofs" => &["ampoule-sandbox"],
        // ADR 0056: the VM sandbox's composition is a library, and the command calls it; the command
        // uses no adapter of the VM sandbox itself.
        "ampoule-vm" => &[
            "ampoule-sandbox",
            "ampoule-policy",
            "ampoule-data",
            "ampoule-receipt",
            "ampoule-toolchain",
            "ampoule-process",
            "ampoule-agent",
            "ampoule-clone",
            "ampoule-krun",
            "ampoule-relay",
            "ampoule-image",
            "ampoule-download",
            "ampoule-erofs",
        ],
        "ampoule-cli" => &[
            "ampoule",
            "ampoule-process",
            "ampoule-sandbox",
            "ampoule-policy",
            "ampoule-data",
            "ampoule-vm",
            "ampoule-appsandbox",
            "ampoule-landlock",
            "ampoule-receipt",
            "ampoule-toolchain",
            "ampoule-download",
        ],
        other => panic!("crate '{other}' has no dependency rule; add one with its ADR"),
    }
}

/// The ampoule crates named in a manifest's normal dependencies (not dev-dependencies).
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
            if name.starts_with("ampoule") {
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
    assert_eq!(checked, 22, "every crate in crates/ must have a rule");
}

#[test]
fn the_core_depends_on_nothing_at_all() {
    let manifest =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ampoule/Cargo.toml"))
            .unwrap();
    let section = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("a [dependencies] section")
        .split('[')
        .next()
        .unwrap();
    assert!(
        section.trim().is_empty(),
        "the core has dependencies: {section}"
    );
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

/// ADR 0001, amended by ADR 0005: only the platform adapters have `unsafe` code.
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
                "ampoule-process" | "ampoule-clone" | "ampoule-agent" | "ampoule-krun"
            ) {
                assert!(!uses_unsafe(&text), "{} has unsafe code", path.display());
            }
        }
    }
}

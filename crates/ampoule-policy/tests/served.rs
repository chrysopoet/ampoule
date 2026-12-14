//! ADR cz6e: potion serves every project file the toolchain catalog served. The catalog had rust
//! 1.100.1, node 26.14.0, go 1.27.4 and gcc 16.2.0 (the linker a Rust project calls) for aarch64,
//! found from the same marker files. For each file, pinned to the catalog's version or pinning
//! none, a first policy names a pack potion's installer plans on aarch64, at the catalog's version,
//! and a Rust project brings the userland, whose C compiler is that gcc.

use std::fs;

/// Each marker file the catalog served, its text, and the packs a policy names for it.
const SERVED: &[(&str, &str, &[&str])] = &[
    (
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.100.1\"\n",
        &["rust@1.100.1", "userland"],
    ),
    ("rust-toolchain", "1.100.1\n", &["rust@1.100.1", "userland"]),
    (
        "Cargo.toml",
        "[package]\nname = \"x\"\n",
        &["rust@1.100.1", "userland"],
    ),
    (".node-version", "26.14.0\n", &["node@26.14.0"]),
    (".nvmrc", "26.14.0\n", &["node@26.14.0"]),
    (
        "package.json",
        "{\"engines\": {\"node\": \">=20\"}}",
        &["node@26.14.0"],
    ),
    ("go.mod", "module x\n\ngo 1.27.4\n", &["go@1.27.4"]),
    ("go.mod", "module x\n\ngo 1.27\n", &["go@1.27.4"]),
];

#[test]
fn potion_serves_every_project_file_the_catalog_served() {
    for (file, text, expected) in SERVED {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(file), text).unwrap();
        let proposal = ampoule_policy::propose(dir.path());
        let named: Vec<String> = proposal.toolchains.iter().map(|d| d.reference()).collect();
        let wanted: Vec<String> = expected
            .iter()
            .map(|r| match *r {
                "userland" => format!("userland@{}", ampoule_potion::USERLAND_VERSION),
                other => other.to_string(),
            })
            .collect();
        assert_eq!(named, wanted, "{file}: {text}");
        for reference in &named {
            let pack =
                ampoule_potion::PackRef::parse(reference).expect("a reference ampoule takes");
            let plan = ampoule_potion::installer(pack.kind)
                .plan(&pack.version, "aarch64")
                .unwrap_or_else(|e| panic!("{file}: potion plans no {reference}: {e:?}"));
            assert_eq!(plan.version, pack.version);
            assert!(
                !plan.hosts.is_empty(),
                "{reference} names the hosts it reaches"
            );
        }
    }
}

/// The userland's compiler is the catalog's gcc 16.2.
#[test]
fn the_userland_holds_the_catalogs_gcc() {
    let gcc = potion_apk::PACKAGES
        .iter()
        .find(|p| p.name == "gcc")
        .expect("the userland pins gcc");
    assert!(gcc.version.starts_with("16.2.0"), "{}", gcc.version);
}

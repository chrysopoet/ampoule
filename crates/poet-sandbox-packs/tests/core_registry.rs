//! `registry_hosts` and `goproxy_hosts`: the hosts a build of a project reaches, read from its
//! registry settings and lock files, with unit and generated (property) tests.

use poet_sandbox_packs::core as potion;
use poet_sandbox_packs::testkit as potion_testkit;
use potion::{default_hosts, goproxy_hosts, registry_files, registry_hosts, Kind, RegistryError};
use potion_testkit::FakeProject;
use proptest::prelude::*;

fn hosts(kind: Kind, files: &[(&str, &str)]) -> Result<Vec<String>, RegistryError> {
    let project = files
        .iter()
        .fold(FakeProject::new(), |p, (name, text)| p.with(name, text));
    registry_hosts(kind, &project)
}

fn ok(kind: Kind, files: &[(&str, &str)]) -> Vec<String> {
    hosts(kind, files).expect("hosts")
}

fn names(hosts: &[&str]) -> Vec<String> {
    hosts.iter().map(|h| h.to_string()).collect()
}

fn unparsed(file: &str) -> RegistryError {
    RegistryError::Unparsed {
        file: file.to_string(),
    }
}

fn bad_url(file: &str) -> RegistryError {
    RegistryError::BadUrl {
        file: file.to_string(),
    }
}

#[test]
fn a_project_with_no_registry_file_reaches_its_kinds_default_hosts() {
    for kind in Kind::ALL {
        let mut defaults = names(default_hosts(kind));
        defaults.sort();
        assert_eq!(ok(kind, &[]), defaults, "{kind:?}");
    }
    assert_eq!(
        ok(Kind::Rust, &[]),
        names(&["index.crates.io", "static.crates.io"])
    );
    assert!(ok(Kind::Userland, &[]).is_empty());
    assert!(registry_files(Kind::Go).is_empty());
}

#[test]
fn a_cargo_source_replacing_crates_io_is_the_only_registry_host() {
    let config = r#"
        [source.crates-io]
        replace-with = "mirror"
        [source.mirror]
        replace-with = "company"
        [source.company]
        registry = "sparse+https://Cargo.Example.com:8443/index/"
    "#;
    assert_eq!(
        ok(Kind::Rust, &[(".cargo/config.toml", config)]),
        names(&["cargo.example.com"])
    );
    let git = "[source.crates-io]\nreplace-with = 'g'\n[source.g]\ngit = 'ssh://git@git.example.com/index.git'\n";
    assert_eq!(
        ok(Kind::Rust, &[(".cargo/config.toml", git)]),
        names(&["git.example.com"])
    );
}

#[test]
fn a_vendored_cargo_source_reaches_no_host() {
    let config =
        "[source.crates-io]\nreplace-with = 'vendored'\n[source.vendored]\ndirectory = 'vendor'\n";
    assert!(ok(Kind::Rust, &[(".cargo/config.toml", config)]).is_empty());
    let local = "[source.crates-io]\nreplace-with = 'l'\n[source.l]\nlocal-registry = 'reg'\n";
    assert!(ok(Kind::Rust, &[(".cargo/config.toml", local)]).is_empty());
}

#[test]
fn cargo_registries_and_a_replacement_named_in_them_add_their_index_hosts() {
    let config = r#"
        [source.crates-io]
        replace-with = "inner"
        [registries.inner]
        index = "sparse+https://inner.example.com/"
        [registries.other]
        index = "https://other.example.com/git/index"
        token = "never-read"
    "#;
    assert_eq!(
        ok(Kind::Rust, &[(".cargo/config.toml", config)]),
        names(&["inner.example.com", "other.example.com"])
    );
    let added = "[registries.other]\nindex = 'sparse+https://other.example.com/'\n";
    assert_eq!(
        ok(Kind::Rust, &[(".cargo/config.toml", added)]),
        names(&["index.crates.io", "other.example.com", "static.crates.io"])
    );
}

#[test]
fn cargo_reads_config_before_config_toml_as_cargo_does() {
    let old = "[source.crates-io]\nreplace-with = 'a'\n[source.a]\nregistry = 'sparse+https://a.example.com/'\n";
    let new = "[source.crates-io]\nreplace-with = 'b'\n[source.b]\nregistry = 'sparse+https://b.example.com/'\n";
    assert_eq!(
        ok(
            Kind::Rust,
            &[(".cargo/config", old), (".cargo/config.toml", new)]
        ),
        names(&["a.example.com"])
    );
}

#[test]
fn a_replacement_chain_that_loops_or_names_nothing_is_unparsed() {
    let cycle = "[source.crates-io]\nreplace-with = 'a'\n[source.a]\nreplace-with = 'crates-io'\n";
    let endless = "[source.crates-io]\nreplace-with = 'a'\n[source.a]\nreplace-with = 'b'\n[source.b]\nreplace-with = 'a'\n";
    let unknown = "[source.crates-io]\nreplace-with = 'nowhere'\n";
    for config in [cycle, endless, unknown, "not toml ["] {
        assert_eq!(
            hosts(Kind::Rust, &[(".cargo/config.toml", config)]),
            Err(unparsed(".cargo/config.toml")),
            "{config}"
        );
    }
}

#[test]
fn cargo_lock_adds_the_hosts_of_every_source_but_crates_io() {
    let lock = r#"
        version = 4
        [[package]]
        name = "a"
        source = "registry+https://github.com/rust-lang/crates.io-index"
        [[package]]
        name = "b"
        source = "sparse+https://index.crates.io/"
        [[package]]
        name = "c"
        source = "git+https://git.example.com/c.git?rev=1#abc"
        [[package]]
        name = "d"
        source = "sparse+https://alt.example.com/index/"
        [[package]]
        name = "local"
    "#;
    assert_eq!(
        ok(Kind::Rust, &[("Cargo.lock", lock)]),
        names(&[
            "alt.example.com",
            "git.example.com",
            "index.crates.io",
            "static.crates.io"
        ])
    );
}

#[test]
fn npmrc_registry_replaces_the_default_and_a_scope_adds_a_host() {
    let npmrc = "; comment\n# comment\nregistry = \"https://npm.example.com/\"\n@co:registry=https://co.example.com/npm/\n//npm.example.com/:_authToken=never-read\nalways-auth=true\n";
    assert_eq!(
        ok(Kind::Node, &[(".npmrc", npmrc)]),
        names(&["co.example.com", "npm.example.com"])
    );
    let scoped = "@co:registry=https://co.example.com/\n";
    assert_eq!(
        ok(Kind::Node, &[(".npmrc", scoped)]),
        names(&["co.example.com", "registry.npmjs.org"])
    );
}

#[test]
fn an_npmrc_registry_from_the_environment_is_refused() {
    let npmrc = "registry=${NPM_REGISTRY}\n";
    assert_eq!(
        hosts(Kind::Node, &[(".npmrc", npmrc)]),
        Err(RegistryError::FromEnvironment {
            file: ".npmrc".to_string()
        })
    );
}

#[test]
fn package_lock_adds_every_resolved_host_and_skips_files_on_the_disk() {
    let lock = r#"{
        "lockfileVersion": 3,
        "packages": {
            "": {"name": "app"},
            "node_modules/a": {"resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz"},
            "node_modules/b": {"resolved": "https://cdn.example.com/b.tgz"},
            "node_modules/c": {"resolved": "file:../c"},
            "node_modules/d": {"resolved": "git+ssh://git@git.example.com/d.git#abc"}
        },
        "dependencies": {"e": {"resolved": "https://old.example.com/e.tgz", "dependencies": {"f": {"resolved": "https://nested.example.com/f.tgz"}}}}
    }"#;
    assert_eq!(
        ok(Kind::Node, &[("package-lock.json", lock)]),
        names(&[
            "cdn.example.com",
            "git.example.com",
            "nested.example.com",
            "old.example.com",
            "registry.npmjs.org"
        ])
    );
    assert_eq!(
        hosts(Kind::Node, &[("package-lock.json", "{")]),
        Err(unparsed("package-lock.json"))
    );
}

#[test]
fn a_default_uv_index_replaces_pypi_and_another_index_adds_a_host() {
    let default =
        "[[tool.uv.index]]\nname = 'co'\nurl = 'https://py.example.com/simple'\ndefault = true\n";
    assert_eq!(
        ok(Kind::Python, &[("pyproject.toml", default)]),
        names(&["py.example.com"])
    );
    let extra = "[[tool.uv.index]]\nname = 'torch'\nurl = 'https://download.example.org/whl/cpu'\n";
    assert_eq!(
        ok(Kind::Python, &[("pyproject.toml", extra)]),
        names(&["download.example.org", "files.pythonhosted.org", "pypi.org"])
    );
    let old = "[tool.uv]\nindex-url = 'https://a.example.com/simple'\nextra-index-url = ['https://b.example.com/simple']\n";
    assert_eq!(
        ok(Kind::Python, &[("pyproject.toml", old)]),
        names(&["a.example.com", "b.example.com"])
    );
}

#[test]
fn a_primary_poetry_source_replaces_pypi_unless_pypi_is_named() {
    let primary = "[[tool.poetry.source]]\nname = 'co'\nurl = 'https://py.example.com/simple/'\n";
    assert_eq!(
        ok(Kind::Python, &[("pyproject.toml", primary)]),
        names(&["py.example.com"])
    );
    let supplemental = "[[tool.poetry.source]]\nname = 'co'\nurl = 'https://py.example.com/simple/'\npriority = 'supplemental'\n";
    let with_pypi = format!("{primary}[[tool.poetry.source]]\nname = 'PyPI'\n");
    for project in [supplemental, with_pypi.as_str()] {
        assert_eq!(
            ok(Kind::Python, &[("pyproject.toml", project)]),
            names(&["files.pythonhosted.org", "py.example.com", "pypi.org"]),
            "{project}"
        );
    }
}

#[test]
fn uv_lock_adds_the_hosts_of_registries_sources_and_files() {
    let lock = r#"
        version = 1
        [[package]]
        name = "a"
        source = { registry = "https://pypi.org/simple" }
        sdist = { url = "https://files.pythonhosted.org/a.tar.gz" }
        wheels = [{ url = "https://wheels.example.com/a.whl" }]
        [[package]]
        name = "b"
        source = { git = "https://git.example.com/b.git?rev=1#abc" }
        [[package]]
        name = "c"
        source = { editable = "." }
        [[package]]
        name = "d"
        source = { registry = "../local-index" }
    "#;
    assert_eq!(
        ok(Kind::Python, &[("uv.lock", lock)]),
        names(&[
            "files.pythonhosted.org",
            "git.example.com",
            "pypi.org",
            "wheels.example.com"
        ])
    );
}

#[test]
fn a_url_with_no_plain_host_is_a_bad_url() {
    for url in [
        "file:///srv/registry",
        "ftp://ftp.example.com/",
        "git@github.com:org/index.git",
        "https://[::1]:8080/",
        "https:///nohost",
        "https://bad_host.example.com/",
    ] {
        let npmrc = format!("registry={url}\n");
        assert_eq!(
            hosts(Kind::Node, &[(".npmrc", &npmrc)]),
            Err(bad_url(".npmrc")),
            "{url}"
        );
    }
}

#[test]
fn a_file_that_is_there_and_unreadable_is_unreadable() {
    let project = FakeProject::new().unreadable("Cargo.lock");
    assert_eq!(
        registry_hosts(Kind::Rust, &project),
        Err(RegistryError::Unreadable {
            file: "Cargo.lock".to_string()
        })
    );
    let not_utf8 = FakeProject::new().with(".npmrc", [0xff, 0xfe]);
    assert_eq!(
        registry_hosts(Kind::Node, &not_utf8),
        Err(unparsed(".npmrc"))
    );
}

#[test]
fn goproxy_names_its_proxies_up_to_off_or_a_direct_fallback() {
    assert_eq!(goproxy_hosts("").unwrap(), names(&["proxy.golang.org"]));
    assert_eq!(
        goproxy_hosts("https://proxy.golang.org,direct").unwrap(),
        names(&["proxy.golang.org"])
    );
    assert_eq!(
        goproxy_hosts("https://a.example.com|https://user:pw@B.example.com:8443/p,direct,https://never.example.com").unwrap(),
        names(&["a.example.com", "b.example.com"])
    );
    assert!(goproxy_hosts("off").unwrap().is_empty());
    assert_eq!(goproxy_hosts("direct"), Err(RegistryError::Direct));
    assert_eq!(
        goproxy_hosts("ftp://x.example.com"),
        Err(bad_url("GOPROXY"))
    );
}

/// Each registry file of each kind, for the property tests.
fn every_file() -> Vec<(Kind, &'static str)> {
    Kind::ALL
        .into_iter()
        .flat_map(|k| registry_files(k).iter().map(move |f| (k, *f)))
        .collect()
}

proptest! {
    /// Any bytes or text in any registry file give hosts or an error, and never a panic.
    #[test]
    fn any_registry_file_gives_hosts_or_an_error(index in 0usize..7, bytes in proptest::collection::vec(any::<u8>(), 0..512), text in ".{0,256}") {
        let (kind, file) = every_file()[index];
        let _ = registry_hosts(kind, &FakeProject::new().with(file, &bytes));
        let _ = registry_hosts(kind, &FakeProject::new().with(file, &text));
        let _ = goproxy_hosts(&text);
    }

    /// A credential in a registry's URL is in no host and in no error.
    #[test]
    fn a_credential_in_a_url_is_never_given_back(secret in "[A-Za-z0-9]{12,24}", host in "[a-z]{1,10}\\.example\\.com", bad in any::<bool>()) {
        let scheme = if bad { "ftp" } else { "https" };
        let url = format!("{scheme}://user:{secret}@{host}/index/");
        let files = [
            (Kind::Node, ".npmrc", format!("registry={url}\n//{host}/:_authToken={secret}\n")),
            (Kind::Rust, ".cargo/config.toml", format!("[registries.r]\nindex = 'sparse+{url}'\ntoken = '{secret}'\n")),
            (Kind::Python, "pyproject.toml", format!("[[tool.uv.index]]\nname = 'i'\nurl = '{url}'\n")),
        ];
        for (kind, file, text) in files {
            let got = format!("{:?}", registry_hosts(kind, &FakeProject::new().with(file, &text)));
            prop_assert!(!got.contains(&secret), "{}", got);
        }
        let proxy = format!("{:?}", goproxy_hosts(&url));
        prop_assert!(!proxy.contains(&secret), "{}", proxy);
    }
}

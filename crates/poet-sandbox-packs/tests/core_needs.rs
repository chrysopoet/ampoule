//! `needs` and the parsers of each project file, with unit and generated (property) tests.

use std::collections::BTreeMap;

use poet_sandbox_packs::core as potion;
use potion::{exact_version, needs, Kind, Need, Pin, ProjectFiles, Read, SHARED_MARKERS};
use proptest::prelude::*;

/// The pin in a marker file of one kind, which names its kind whatever its bytes.
fn pin_of(name: &str, bytes: &[u8]) -> Pin {
    assert!(
        !SHARED_MARKERS.contains(&name),
        "{name} names several kinds"
    );
    let kind = Kind::ALL
        .into_iter()
        .find(|k| k.markers().contains(&name))
        .expect("a marker");
    potion::pin_of(kind, name, bytes).expect("a file of one kind names its kind")
}

#[derive(Default)]
struct Project(BTreeMap<String, Read>);

impl Project {
    fn with(files: &[(&str, &str)]) -> Project {
        Project(
            files
                .iter()
                .map(|(n, t)| (n.to_string(), Read::Bytes(t.as_bytes().to_vec())))
                .collect(),
        )
    }
}

impl ProjectFiles for Project {
    fn read(&self, name: &str) -> Read {
        self.0.get(name).cloned().unwrap_or(Read::Missing)
    }
}

fn summary(found: &[Need]) -> Vec<(&'static str, Pin, &str)> {
    found
        .iter()
        .map(|n| (n.kind.name(), n.pin.clone(), n.file.as_str()))
        .collect()
}

#[test]
fn each_marker_names_its_kind_in_order() {
    let p = Project::with(&[
        ("pyproject.toml", "[project]\nname = \"x\"\n"),
        ("go.mod", "module x\n"),
        ("package.json", "{}"),
        ("Cargo.toml", "[package]\n"),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("rust", Pin::Unpinned, "Cargo.toml"),
            ("node", Pin::Unpinned, "package.json"),
            ("go", Pin::Unpinned, "go.mod"),
            ("python", Pin::Unpinned, "pyproject.toml"),
        ]
    );
}

#[test]
fn nothing_without_a_marker() {
    assert!(needs(&Project::with(&[("README.md", "")])).is_empty());
}

#[test]
fn requirements_and_uv_lock_detect_python_after_pyproject() {
    assert_eq!(
        summary(&needs(&Project::with(&[(
            "requirements.txt",
            "pytest==8.3.0\n"
        )]))),
        [("python", Pin::Unpinned, "requirements.txt")]
    );
    assert_eq!(
        summary(&needs(&Project::with(&[("uv.lock", "version = 1\n")]))),
        [("python", Pin::Unpinned, "uv.lock")]
    );
    assert_eq!(
        summary(&needs(&Project::with(&[
            (
                "pyproject.toml",
                "[project]\nrequires-python = \"==3.12.4\"\n"
            ),
            ("requirements.txt", "pytest==8.3.0\n"),
        ]))),
        [("python", Pin::Exact("3.12.4".into()), "pyproject.toml")]
    );
}

#[test]
fn the_first_rust_marker_wins_and_gives_the_pin() {
    let p = Project::with(&[
        ("Cargo.toml", ""),
        ("rust-toolchain", "1.90.0\n"),
        (
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.100.1\"\n",
        ),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [("rust", Pin::Exact("1.100.1".into()), "rust-toolchain.toml")]
    );
    let p = Project::with(&[("Cargo.toml", ""), ("rust-toolchain", "1.90.0\nignored\n")]);
    assert_eq!(
        summary(&needs(&p)),
        [("rust", Pin::Exact("1.90.0".into()), "rust-toolchain")]
    );
}

#[test]
fn a_version_managers_file_comes_before_the_manifest() {
    let p = Project::with(&[
        ("package.json", r#"{"engines": {"node": "26.0.0"}}"#),
        (".nvmrc", "v26.14.0\n"),
        (
            "pyproject.toml",
            "[project]\nrequires-python = \"==3.12.1\"\n",
        ),
        (".python-version", "3.13.18\n"),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("node", Pin::Exact("26.14.0".into()), ".nvmrc"),
            ("python", Pin::Exact("3.13.18".into()), ".python-version"),
        ]
    );
    let p = Project::with(&[(".nvmrc", "v26.14.0\n"), (".node-version", "26.15.0\n")]);
    assert_eq!(
        summary(&needs(&p)),
        [("node", Pin::Exact("26.15.0".into()), ".node-version")]
    );
}

#[test]
fn a_version_file_pins_its_first_line_that_is_not_a_comment() {
    for name in [".node-version", ".nvmrc", ".python-version"] {
        assert_eq!(
            pin_of(name, b"# pinned\n\n  3.13.18  # the newest\n3.12.0\n"),
            Pin::Exact("3.13.18".into()),
            "{name}"
        );
        assert_eq!(pin_of(name, b"lts/*\n"), Pin::Unpinned, "{name}");
        assert_eq!(pin_of(name, b"3.13\n"), Pin::Unpinned, "{name}");
        assert_eq!(pin_of(name, b""), Pin::Unpinned, "{name}");
        assert_eq!(pin_of(name, &[0xff]), Pin::Unparsed, "{name}");
    }
}

#[test]
fn pyproject_pins_only_an_exact_requires_python() {
    let pin = |t: &str| pin_of("pyproject.toml", t.as_bytes());
    assert_eq!(
        pin("[project]\nrequires-python = \"==3.13.18\"\n"),
        Pin::Exact("3.13.18".into())
    );
    assert_eq!(
        pin("[project]\nrequires-python = \">=3.11\"\n"),
        Pin::Unpinned
    );
    assert_eq!(
        pin("[project]\nrequires-python = \"==3.13.*\"\n"),
        Pin::Unpinned
    );
    assert_eq!(pin("[tool.uv]\n"), Pin::Unpinned);
    assert_eq!(pin("[project\n"), Pin::Unparsed);
}

#[test]
fn go_prefers_the_toolchain_line() {
    let pin = pin_of("go.mod", b"module x\n\ngo 1.26.0\ntoolchain go1.99.0\n");
    assert_eq!(pin, Pin::Exact("1.99.0".into()));
    assert_eq!(
        pin_of("go.mod", b"module x\ngo 1.26.0\n"),
        Pin::Exact("1.26.0".into())
    );
    assert_eq!(pin_of("go.mod", b"module x\ngo 1.27\n"), Pin::Unpinned);
}

#[test]
fn a_range_or_a_channel_is_no_pin_and_a_leading_v_is_dropped() {
    assert_eq!(
        pin_of(
            "rust-toolchain.toml",
            b"[toolchain]\nchannel = \"stable\"\n"
        ),
        Pin::Unpinned
    );
    assert_eq!(
        pin_of("package.json", br#"{"engines": {"node": ">=20"}}"#),
        Pin::Unpinned
    );
    assert_eq!(
        pin_of("package.json", br#"{"engines": {"node": "v26.14.0"}}"#),
        Pin::Exact("26.14.0".into())
    );
}

#[test]
fn a_broken_or_unreadable_file_still_names_its_kind_and_says_so() {
    let mut p = Project::with(&[
        ("package.json", "{not json"),
        ("rust-toolchain.toml", "= x"),
    ]);
    p.0.insert("go.mod".into(), Read::Unreadable);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("rust", Pin::Unparsed, "rust-toolchain.toml"),
            ("node", Pin::Unparsed, "package.json"),
            ("go", Pin::Unread, "go.mod"),
        ]
    );
    assert_eq!(pin_of("go.mod", &[0xff, 0xfe]), Pin::Unparsed);
    assert_eq!(pin_of("Cargo.toml", &[0xff]), Pin::Unpinned);
}

#[test]
fn kinds_have_stable_names() {
    let names: Vec<_> = Kind::ALL.iter().map(|k| k.name()).collect();
    assert_eq!(names, ["rust", "node", "go", "python", "userland"]);
}

fn shared(kind: Kind, name: &str, text: &str) -> Option<Pin> {
    potion::pin_of(kind, name, text.as_bytes())
}

#[test]
fn a_shared_file_pins_each_kind_it_names() {
    let tools = "# asdf\nnodejs 26.14.0 24.1.0 # the newest first\ngolang 1.26.0\n\npython 3.13.18\nrust stable\n";
    assert_eq!(
        shared(Kind::Node, ".tool-versions", tools),
        Some(Pin::Exact("26.14.0".into()))
    );
    assert_eq!(
        shared(Kind::Go, ".tool-versions", tools),
        Some(Pin::Exact("1.26.0".into()))
    );
    assert_eq!(
        shared(Kind::Python, ".tool-versions", tools),
        Some(Pin::Exact("3.13.18".into()))
    );
    assert_eq!(
        shared(Kind::Rust, ".tool-versions", tools),
        Some(Pin::Unpinned)
    );
    assert_eq!(
        shared(Kind::Node, ".tool-versions", "node 26.14.0\nnode 24.1.0\n"),
        Some(Pin::Exact("26.14.0".into())),
        "the first line of a tool"
    );
    let mise = r#"
[env]
NODE_ENV = "production"

[tools]
node = "26.14.0"
"core:go" = ["1.26.0", "1.25.3"]
python = { version = "3.13.18", virtualenv = ".venv" }
rust = "latest"
"#;
    for name in ["mise.toml", ".mise.toml"] {
        assert_eq!(
            shared(Kind::Node, name, mise),
            Some(Pin::Exact("26.14.0".into()))
        );
        assert_eq!(
            shared(Kind::Go, name, mise),
            Some(Pin::Exact("1.26.0".into()))
        );
        assert_eq!(
            shared(Kind::Python, name, mise),
            Some(Pin::Exact("3.13.18".into()))
        );
        assert_eq!(shared(Kind::Rust, name, mise), Some(Pin::Unpinned));
        assert_eq!(
            shared(Kind::Node, name, "[tools]\nnodejs = \"lts\"\n"),
            Some(Pin::Unpinned)
        );
        assert_eq!(
            shared(Kind::Node, name, "[tools]\nnode = 26\n"),
            Some(Pin::Unpinned)
        );
    }
}

#[test]
fn a_shared_file_that_does_not_name_a_kind_is_passed_over() {
    assert_eq!(shared(Kind::Go, ".tool-versions", "nodejs 26.14.0\n"), None);
    assert_eq!(shared(Kind::Go, "mise.toml", "[env]\nA = \"1\"\n"), None);
    assert_eq!(shared(Kind::Go, "mise.toml", "tools = 1\n"), None);
    assert_eq!(
        shared(Kind::Go, "package.json", "{}"),
        None,
        "no marker of go"
    );
    assert_eq!(shared(Kind::Userland, "mise.toml", "[tools]\n"), None);
    let p = Project::with(&[
        ("package.json", r#"{"engines": {"node": "26.0.0"}}"#),
        ("mise.toml", "[tools]\npython = \"3.13.18\"\n"),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("node", Pin::Exact("26.0.0".into()), "package.json"),
            ("python", Pin::Exact("3.13.18".into()), "mise.toml"),
        ]
    );
}

#[test]
fn a_kinds_own_file_comes_first_then_the_shared_files_then_the_manifest() {
    let p = Project::with(&[
        (
            "rust-toolchain.toml",
            "[toolchain]\nchannel = \"1.101.0\"\n",
        ),
        ("Cargo.toml", "[package]\n"),
        ("package.json", r#"{"engines": {"node": ">=20"}}"#),
        ("go.mod", "module x\ngo 1.26.0\n"),
        ("pyproject.toml", "[project]\n"),
        (
            ".tool-versions",
            "rust 1.90.0\nnodejs 24.1.0\ngolang 1.25.0\npython 3.12.1\n",
        ),
        ("mise.toml", "[tools]\nnode = \"26.14.0\"\n"),
        (".mise.toml", "[tools]\npython = \"3.13.18\"\n"),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("rust", Pin::Exact("1.101.0".into()), "rust-toolchain.toml"),
            ("node", Pin::Exact("26.14.0".into()), "mise.toml"),
            ("go", Pin::Exact("1.26.0".into()), "go.mod"),
            ("python", Pin::Exact("3.13.18".into()), ".mise.toml"),
        ]
    );
    let p = Project::with(&[
        ("Cargo.toml", "[package]\n"),
        (".tool-versions", "rust 1.90.0\n"),
    ]);
    assert_eq!(
        summary(&needs(&p)),
        [("rust", Pin::Exact("1.90.0".into()), ".tool-versions")]
    );
}

#[test]
fn a_broken_shared_file_stands_for_each_kind_a_later_marker_shows() {
    let mut p = Project::with(&[
        ("mise.toml", "[tools\n"),
        ("package.json", r#"{"engines": {"node": "26.0.0"}}"#),
        ("pyproject.toml", "[project]\n"),
        (".python-version", "3.13.18\n"),
    ]);
    p.0.insert(".tool-versions".into(), Read::Unreadable);
    assert_eq!(
        summary(&needs(&p)),
        [
            ("node", Pin::Unparsed, "mise.toml"),
            ("python", Pin::Exact("3.13.18".into()), ".python-version"),
        ],
        "no other marker of rust or go, and python's own file comes first"
    );
    let mut p = Project::with(&[("Cargo.toml", "")]);
    p.0.insert(".tool-versions".into(), Read::Unreadable);
    assert_eq!(
        summary(&needs(&p)),
        [("rust", Pin::Unread, ".tool-versions")]
    );
    assert_eq!(
        shared(Kind::Go, ".tool-versions", "\u{fffd}"),
        None,
        "UTF-8 that names no kind"
    );
    assert_eq!(
        potion::pin_of(Kind::Go, ".tool-versions", &[0xff]),
        Some(Pin::Unparsed)
    );
    let p = Project::with(&[("mise.toml", "[tools\n")]);
    assert!(
        needs(&p).is_empty(),
        "a broken shared file alone shows no kind"
    );
}

const MARKERS: [&str; 9] = [
    "rust-toolchain.toml",
    "rust-toolchain",
    "Cargo.toml",
    ".node-version",
    ".nvmrc",
    "package.json",
    "go.mod",
    ".python-version",
    "pyproject.toml",
];

proptest! {
    /// Any bytes, in any marker file, give a pin and never a panic.
    #[test]
    fn any_bytes_give_a_pin(index in 0usize..MARKERS.len(), bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = pin_of(MARKERS[index], &bytes);
    }

    /// Any bytes or text in a shared file, for any kind, give a pin or none, and never a panic.
    #[test]
    fn any_shared_file_gives_a_pin_or_none(kind in 0usize..Kind::ALL.len(), index in 0usize..SHARED_MARKERS.len(), bytes in proptest::collection::vec(any::<u8>(), 0..512), text in ".{0,256}") {
        let _ = potion::pin_of(Kind::ALL[kind], SHARED_MARKERS[index], &bytes);
        let _ = potion::pin_of(Kind::ALL[kind], SHARED_MARKERS[index], text.as_bytes());
        let _ = needs(&Project::with(&[(SHARED_MARKERS[index], &text), ("Cargo.toml", "")]));
    }

    /// Every exact version written in each shared file's forms is read back for its kind.
    #[test]
    fn an_exact_version_is_read_back_from_every_shared_form(a in 0u32..1000, b in 0u32..1000, c in 0u32..1000, kind in 0usize..4) {
        let v = format!("{a}.{b}.{c}");
        let kind = Kind::ALL[kind];
        let tool = kind.name();
        let forms = [
            (".tool-versions", format!("# pins\n{tool} {v} 0.0.1\n")),
            ("mise.toml", format!("[tools]\n{tool} = \"{v}\"\n")),
            (".mise.toml", format!("[tools]\n\"core:{tool}\" = [\"{v}\"]\n")),
            ("mise.toml", format!("[tools]\n{tool} = {{ version = \"v{v}\" }}\n")),
        ];
        for (name, text) in forms {
            prop_assert_eq!(potion::pin_of(kind, name, text.as_bytes()), Some(Pin::Exact(v.clone())));
        }
    }

    /// Any text, too, which reaches the format parsers past the UTF-8 check.
    #[test]
    fn any_text_gives_a_pin(index in 0usize..MARKERS.len(), text in ".{0,256}") {
        let _ = pin_of(MARKERS[index], text.as_bytes());
    }

    /// Every exact version written in each file's form is read back as that version.
    #[test]
    fn an_exact_version_is_read_back_from_every_form(a in 0u32..1000, b in 0u32..1000, c in 0u32..1000) {
        let v = format!("{a}.{b}.{c}");
        let forms = [
            ("rust-toolchain.toml", format!("[toolchain]\nchannel = \"{v}\"\n")),
            ("rust-toolchain", format!("{v}\n")),
            ("package.json", format!(r#"{{"engines": {{"node": "={v}"}}}}"#)),
            ("go.mod", format!("module m\ngo {v}\n")),
            ("go.mod", format!("module m\ngo 1.0\ntoolchain go{v}\n")),
            (".node-version", format!("{v}\n")),
            (".nvmrc", format!("v{v} # the project's\n")),
            (".python-version", format!("# pinned\n{v}\n")),
            ("pyproject.toml", format!("[project]\nrequires-python = \"=={v}\"\n")),
        ];
        for (name, text) in forms {
            prop_assert_eq!(pin_of(name, text.as_bytes()), Pin::Exact(v.clone()));
        }
    }

    /// An exact version has three parts of digits, and nothing else is one.
    #[test]
    fn exact_versions_have_three_numeric_parts(text in "[0-9.v= a-z<>]{0,12}") {
        if let Some(v) = exact_version(&text) {
            let parts: Vec<&str> = v.split('.').collect();
            prop_assert_eq!(parts.len(), 3);
            prop_assert!(parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())));
        }
    }
}

//! Fakes and contracts for potion's ports: a project, an install world, a store and a host that
//! fail on demand, and the contracts every [`ProjectFiles`], `Installer` and `Store` passes.

use std::collections::BTreeMap;

use crate::core::{ProjectFiles, Read};

pub mod install;

pub use install::{
    fake_digest, installer_contract, store_contract, Behaviour, FakeHost, FakeStore, FakeWorld,
    NOT_VERSIONS,
};

/// A project in memory. A file can be made unreadable, to test how a caller handles it.
#[derive(Debug, Clone, Default)]
pub struct FakeProject {
    files: BTreeMap<String, Read>,
}

impl FakeProject {
    /// An empty project.
    pub fn new() -> FakeProject {
        FakeProject::default()
    }

    /// The project with the file `name` holding `text`.
    pub fn with(mut self, name: &str, text: impl AsRef<[u8]>) -> FakeProject {
        self.files
            .insert(name.to_string(), Read::Bytes(text.as_ref().to_vec()));
        self
    }

    /// The project with the file `name` present but unreadable.
    pub fn unreadable(mut self, name: &str) -> FakeProject {
        self.files.insert(name.to_string(), Read::Unreadable);
        self
    }
}

impl ProjectFiles for FakeProject {
    fn read(&self, name: &str) -> Read {
        self.files.get(name).cloned().unwrap_or(Read::Missing)
    }
}

/// The contracts of potion's ports.
pub mod contract {
    use super::*;

    /// Checks a [`ProjectFiles`] built by `make` from files of a project, given as names relative
    /// to its root (parts separated by `/`) and bytes. `make` may return a guard (such as a
    /// temporary folder) kept alive while it is read.
    pub fn project_files<P: ProjectFiles, G>(make: impl Fn(&[(&str, &[u8])]) -> (P, G)) {
        let (project, _guard) = make(&[
            ("Cargo.toml", b"[package]\n"),
            ("go.mod", b"module x\ngo 1.27.4\n"),
            ("package.json", b""),
            (".python-version", b"3.13.18\n"),
            (".cargo/config.toml", b"[net]\n"),
        ]);
        assert_eq!(
            project.read(".cargo/config.toml"),
            Read::Bytes(b"[net]\n".to_vec()),
            "a name in a folder of the project is read"
        );
        assert_eq!(project.read(".cargo/config"), Read::Missing);
        assert_eq!(
            project.read(".python-version"),
            Read::Bytes(b"3.13.18\n".to_vec()),
            "a name that starts with a dot is read"
        );
        assert_eq!(
            project.read("Cargo.toml"),
            Read::Bytes(b"[package]\n".to_vec())
        );
        assert_eq!(
            project.read("go.mod"),
            Read::Bytes(b"module x\ngo 1.27.4\n".to_vec())
        );
        assert_eq!(
            project.read("package.json"),
            Read::Bytes(Vec::new()),
            "an empty file is read"
        );
        assert_eq!(project.read("rust-toolchain.toml"), Read::Missing);
        let found = crate::core::needs(&project);
        let kinds: Vec<_> = found.iter().map(|n| n.kind.name()).collect();
        assert_eq!(kinds, ["rust", "node", "go", "python"]);
        assert_eq!(found[2].pin.exact(), Some("1.27.4"));
        assert_eq!(found[3].pin.exact(), Some("3.13.18"));

        let (empty, _guard) = make(&[]);
        assert!(crate::core::needs(&empty).is_empty());
    }
}

/// A `PATH` for a test that runs an install script on this machine: the stand-ins in `stand_ins`
/// first, then a folder beside it, `tools`, that holds only `sh` and each of `tools` not among the
/// stand-ins, each a link to the program of that name on this machine's own `PATH`. A script that
/// runs a command it does not declare then fails with "not found", so a plan's list of the
/// commands it needs cannot fall behind its script.
///
/// Every stand-in must stand in for one of `tools`, or this panics, so a stand-in cannot hide a
/// command the list lacks. The stand-ins run under the same `PATH`; one that needs other programs
/// sets `PATH` to `$FAKE_PATH`, which the test sets to its own `PATH`. A tool this machine does not
/// have panics, naming it. Unix only.
#[cfg(unix)]
pub fn tools_path(stand_ins: &std::path::Path, tools: &[&str]) -> String {
    for entry in std::fs::read_dir(stand_ins).expect("the stand-ins' folder") {
        let name = entry.expect("a stand-in").file_name();
        let name = name.to_string_lossy();
        assert!(
            tools.contains(&name.as_ref()),
            "the stand-in `{name}` is for no tool the plan names"
        );
    }
    let dir = stand_ins.with_file_name("tools");
    std::fs::create_dir_all(&dir).expect("the tools folder");
    let host = std::env::var_os("PATH").expect("a PATH");
    for tool in std::iter::once(&"sh").chain(tools) {
        let link = dir.join(tool);
        if stand_ins.join(tool).exists() || link.symlink_metadata().is_ok() {
            continue;
        }
        let found = std::env::split_paths(&host)
            .map(|d| d.join(tool))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("this machine has no `{tool}` on its PATH"));
        std::os::unix::fs::symlink(found, link).expect("a link to the tool");
    }
    format!("{}:{}", stand_ins.display(), dir.display())
}

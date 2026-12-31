//! potion gives a project's toolchains as packs, read from what the project itself names.
//!
//! Built so far: [`needs`], which reads a project's own files and says which kinds of toolchain it
//! uses, the version it pins when it pins one, and the file that showed each (ADR p2vx, in the repository's `docs/adr/`). The
//! files are read through the [`ProjectFiles`] port, so the core touches no file system;
//! `potion-fs` reads a folder on the machine. [`install_pack`] makes a pack, and a [`Store`] keeps
//! it and writes its tree back into a folder (ADR f4mr); a [`Lock`]
//! names a project's packs by digest, and [`ensure`] gives one from the store, a folder on the host,
//! or the install world (ADR f4mr). [`registry_hosts`] names the hosts a build of the project
//! reaches for its dependencies, from its registry settings and lock files (ADR zhyj).
//!
//! # Start here
//!
//! ```
//! use poet_sandbox_packs::{needs, Kind, Pin, ProjectFiles, Read};
//!
//! // A project in memory; on the machine, use `poet_sandbox_packs::fs::Folder::new(path)`.
//! struct Project;
//! impl ProjectFiles for Project {
//!     fn read(&self, name: &str) -> Read {
//!         match name {
//!             "rust-toolchain.toml" => Read::Bytes(b"[toolchain]\nchannel = \"1.101.0\"\n".to_vec()),
//!             "package.json" => Read::Bytes(br#"{"engines": {"node": ">=20"}}"#.to_vec()),
//!             _ => Read::Missing,
//!         }
//!     }
//! }
//!
//! let found = needs(&Project);
//! assert_eq!(found.len(), 2);
//! assert_eq!(found[0].kind, Kind::Rust);
//! assert_eq!(found[0].pin, Pin::Exact("1.101.0".to_string()));
//! assert_eq!(found[0].file, "rust-toolchain.toml");
//! assert_eq!(found[1].kind, Kind::Node);
//! assert_eq!(found[1].pin, Pin::Unpinned); // a range is no pin
//! ```

mod install;
mod lock;
mod read;
mod registry;

pub use install::{
    from_hex, hex, install_pack, Digest, InstallError, InstallWorld, Installer, Kept, Pack,
    PackError, Plan, PlanError, Stage, Store, StoreError, MAX_STDERR_BYTES,
};
pub use lock::{
    check, check_named, ensure, ensure_with_progress, review_unused, unused, EnsureError, Ensured,
    Field, Host, HostFolder, Lock, LockError, LockedPack, NoHost, PackCheck, Recovery,
    UnusedReview, FORMAT, MAX_LOCK_BYTES,
};
pub use read::{exact_version, pin_of, SHARED_MARKERS};
pub use registry::{default_hosts, goproxy_hosts, registry_files, registry_hosts, RegistryError};

/// A kind of pack potion knows: a toolchain it finds in a project, or the userland every world needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Rust, named by `rust-toolchain.toml`, `rust-toolchain`, a shared file or `Cargo.toml`.
    Rust,
    /// Node, named by `.node-version`, `.nvmrc`, a shared file or `package.json`.
    Node,
    /// Go, named by `go.mod` or a shared file.
    Go,
    /// Python, named by `.python-version`, a shared file or `pyproject.toml`.
    Python,
    /// The userland: a shell, coreutils, git and a C compiler and linker (ADR n5rb). No project file names it, so [`needs`]
    /// never reports it; a caller asks for it by name.
    Userland,
}

impl Kind {
    /// Every kind, in the order [`needs`] reports them.
    pub const ALL: [Kind; 5] = [
        Kind::Rust,
        Kind::Node,
        Kind::Go,
        Kind::Python,
        Kind::Userland,
    ];

    /// The kind's name, as a policy or a lock writes it: `rust`, `node`, `go`, `python`, `userland`.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Rust => "rust",
            Kind::Node => "node",
            Kind::Go => "go",
            Kind::Python => "python",
            Kind::Userland => "userland",
        }
    }

    /// The files that show this kind, in the order they are tried: the kind's own version files,
    /// then the [shared](SHARED_MARKERS) files of mise and asdf, then the manifest. The first one
    /// that names the kind is the one its pin is read from. The userland has none.
    pub fn markers(self) -> &'static [&'static str] {
        match self {
            Kind::Rust => &[
                "rust-toolchain.toml",
                "rust-toolchain",
                ".mise.toml",
                "mise.toml",
                ".tool-versions",
                "Cargo.toml",
            ],
            Kind::Node => &[
                ".node-version",
                ".nvmrc",
                ".mise.toml",
                "mise.toml",
                ".tool-versions",
                "package.json",
            ],
            Kind::Go => &["go.mod", ".mise.toml", "mise.toml", ".tool-versions"],
            Kind::Python => &[
                ".python-version",
                ".mise.toml",
                "mise.toml",
                ".tool-versions",
                "pyproject.toml",
                "uv.lock",
                "requirements.txt",
                "requirements-dev.txt",
            ],
            Kind::Userland => &[],
        }
    }
}

/// The version a project's file asks for. Each case is one a caller acts on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Pin {
    /// One exact version, `X.Y.Z`, without a leading `v` or `=`.
    Exact(String),
    /// The file names no exact version: no pin, a range, or a channel such as `stable`.
    Unpinned,
    /// The file is there but is not in its format (not UTF-8, not TOML, not JSON).
    Unparsed,
    /// The file is there but could not be read: an error of the system, or larger than a project
    /// file may be.
    Unread,
}

impl Pin {
    /// The exact version, when the file pins one.
    pub fn exact(&self) -> Option<&str> {
        match self {
            Pin::Exact(version) => Some(version),
            _ => None,
        }
    }
}

/// A toolchain a project needs, and the file that showed it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Need {
    /// The kind of toolchain.
    pub kind: Kind,
    /// The version the file asks for.
    pub pin: Pin,
    /// The file that showed it, relative to the project's root.
    pub file: String,
}

/// What reading one file of a project gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// No file of that name in the project.
    Missing,
    /// The file's bytes.
    Bytes(Vec<u8>),
    /// The file is there but could not be read.
    Unreadable,
}

/// The files of a project, as potion reads them. The project is not trusted: whatever the
/// bytes, potion never panics on them.
pub trait ProjectFiles {
    /// The file `name`, relative to the project's root. `name` is one of [`Kind::markers`] or
    /// [`registry_files`]; a name in a folder of the project, such as `.cargo/config.toml`,
    /// separates its parts with `/`.
    fn read(&self, name: &str) -> Read;
}

/// The toolchains the project needs, one for each kind it names, in the order of [`Kind::ALL`].
///
/// A kind is named by the first of its [`Kind::markers`] that names it; its pin is read from that
/// file. A file of one kind that is present but unreadable or broken still names its kind, with a
/// pin that says so. A [shared](SHARED_MARKERS) file that is unreadable or broken cannot say which
/// kinds it names, so it stands for each kind that a later marker shows, with a pin that says so.
pub fn needs(files: &impl ProjectFiles) -> Vec<Need> {
    Kind::ALL
        .into_iter()
        .filter_map(|kind| select(files, kind, None))
        .collect()
}

/// What a marker says about one toolchain, without the file contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    /// There is no file.
    Missing,
    /// A shared file does not name this toolchain.
    Other,
    /// The file's pin or its read or parse problem.
    Found(Pin),
}

/// The ordered evidence for one kind, including lower-priority markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// The winning file and pin, if this kind is needed.
    pub selected: Option<Need>,
    /// Each marker in priority order, including absent files.
    pub markers: Vec<(&'static str, Marker)>,
}

impl Selection {
    /// Whether two readable markers name different exact versions.
    pub fn conflicting_versions(&self) -> bool {
        let mut versions = self.markers.iter().filter_map(|(_, marker)| match marker {
            Marker::Found(Pin::Exact(version)) => Some(version),
            _ => None,
        });
        versions
            .next()
            .is_some_and(|first| versions.any(|v| v != first))
    }
}

/// Explain one selection. Unlike [needs], this reads past the winner to show conflicts.
pub fn explain(files: &impl ProjectFiles, kind: Kind) -> Selection {
    let mut markers = Vec::new();
    let selected = select(files, kind, Some(&mut markers));
    Selection { selected, markers }
}

fn select(
    files: &impl ProjectFiles,
    kind: Kind,
    mut trace: Option<&mut Vec<(&'static str, Marker)>>,
) -> Option<Need> {
    let mut broken = None;
    let mut selected = None;
    for &file in kind.markers() {
        let marker = match files.read(file) {
            Read::Missing => Marker::Missing,
            Read::Unreadable => Marker::Found(Pin::Unread),
            Read::Bytes(bytes) => pin_of(kind, file, &bytes).map_or(Marker::Other, Marker::Found),
        };
        if let Some(log) = &mut trace {
            log.push((file, marker.clone()));
        }
        let Marker::Found(pin) = marker else { continue };
        let need = Need {
            kind,
            pin,
            file: file.into(),
        };
        if SHARED_MARKERS.contains(&file) && matches!(need.pin, Pin::Unread | Pin::Unparsed) {
            broken.get_or_insert(need);
        } else if selected.is_none() {
            selected = Some(broken.take().unwrap_or(need));
            if trace.is_none() {
                break;
            }
        }
    }
    selected
}

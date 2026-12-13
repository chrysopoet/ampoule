//! The sandbox policy file (ADR f3vm): what a command may see and reach, written in TOML so a person
//! can read and review it. [`parse`] reads the file, and [`Policy::from_file`] checks it against the
//! sandbox's rules and gives the grants, the network rules and the sizes of a run. [`schema`]
//! describes the file as JSON Schema, from the same field names the parser reads.
//!
//! The file names no location and no environment variable. A grant's folder is absolute or starts
//! with `~/`; a secret's value is given by the caller, who reads it from wherever its product keeps
//! secrets.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

mod detect;
mod propose;
pub use detect::{detect, Detected};
pub use propose::{
    git_remote, propose, remote_of_config, GitRemote, HostReason, Proposal, ProposedHost,
    ProposedSecret, Transport, GIT_TOKEN,
};
use std::path::{Path, PathBuf};

use ampoule_sandbox::GUEST_PATH_PATTERN as GUEST_PATH;
use ampoule_sandbox::{
    Access, EgressRules, Error, Grant, Host, HostRule, PolicyProblem, Secret, SecretBinding,
    DEFAULT_PROXY_PORT,
};
use ampoule_toolchain::ToolchainRef;
use serde::Deserialize;

/// The file as it is written. Every key is required or defaulted as the schema says, and an unknown
/// key is refused.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyFile {
    /// The digest of the guest image, 64 lowercase hex digits. `None` is the `base` image this
    /// build's lock pins (ADR 0069), resolved by [`resolve_image_digest`].
    #[serde(default)]
    pub image_digest: Option<String>,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// Folders of the host the guest sees besides the workspace.
    #[serde(default)]
    pub grants: Vec<GrantEntry>,
    /// The hosts the relay allows.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// The secrets, each with the hosts it may be sent to.
    #[serde(default)]
    pub secrets: Vec<SecretEntry>,
    /// Paths reviewed even when the project's ignore rules cover them, in their syntax (ADR 0022).
    #[serde(default)]
    pub review: Vec<String>,
    /// The toolchain packs the guest mounts, each `TOOL@VERSION` (ADR 0027).
    #[serde(default)]
    pub toolchains: Vec<String>,
    /// Ports of the host's loopback the guest may reach, each `127.0.0.1:PORT` (ADR 0030).
    #[serde(default)]
    pub ports: Vec<String>,
    /// The guest's proxy port (ADR 0033); [`DEFAULT_PROXY_PORT`] when absent.
    #[serde(default)]
    pub proxy_port: Option<u16>,
    /// Unix sockets of the host the guest may reach, each at a loopback port (ADR 0047).
    #[serde(default)]
    pub sockets: Vec<SocketEntry>,
}

/// A Unix socket of the host, and the guest's port it is reached at (ADR 0047).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketEntry {
    /// The socket on the host: absolute, or starting with `~/`.
    pub path: String,
    /// The guest's loopback port.
    pub port: u16,
}

/// A folder of the host the guest sees.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantEntry {
    /// The folder on the host: absolute, or starting with `~/`.
    pub host: String,
    /// Where it is mounted in the guest.
    pub guest: String,
    /// `ro` or `rw`.
    pub access: AccessEntry,
}

/// How the guest may use a folder, as the file writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum AccessEntry {
    /// Read only.
    #[serde(rename = "ro")]
    Ro,
    /// Read and write.
    #[serde(rename = "rw")]
    Rw,
}

/// A secret and the hosts it may be sent to. Its value is not in the file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretEntry {
    /// The secret's name: letters, digits and `_`.
    pub name: String,
    /// The hosts it may be sent to, which must be allowed hosts.
    pub hosts: Vec<String>,
}

/// Reads the text of a policy file. A syntax error, an unknown key or a wrong kind of value is
/// [`PolicyProblem::Syntax`], with the place it was found.
pub fn parse(text: &str) -> Result<PolicyFile, Error> {
    toml::from_str(text)
        .map_err(|error| Error::PolicyInvalid(PolicyProblem::Syntax(error.to_string())))
}

/// A policy that the sandbox's rules accept: what a run is given.
#[derive(Debug)]
pub struct Policy {
    /// The digest of the image: the one the file names, else the one this build pins (ADR 0069).
    pub image_digest: String,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// The grants, with their folders made absolute.
    pub grants: Vec<Grant>,
    /// The network rules, with the secrets' values.
    pub rules: EgressRules,
    /// Paths reviewed even when ignored (ADR 0022).
    pub review: Vec<String>,
    /// The toolchain packs, one for each tool (ADR 0027).
    pub toolchains: Vec<ToolchainRef>,
    /// The host ports the guest may reach (ADR 0030).
    pub ports: Vec<u16>,
    /// The guest's proxy port (ADR 0033).
    pub proxy_port: u16,
    /// The host sockets the guest may reach (ADR 0047).
    pub sockets: Vec<ampoule_sandbox::HostSocket>,
}

/// The value of a secret by its name: `Ok(None)` when it has none, and `Err` with the reason when it
/// has one that cannot be read.
pub type SecretSource<'a> = &'a dyn Fn(&str) -> Result<Option<Vec<u8>>, String>;

/// Where a policy's `~/` paths and secrets come from. The caller gives them; this crate reads
/// neither the environment nor any file.
pub struct Context<'a> {
    /// The user's home directory, which `~/` stands for.
    pub home: &'a Path,
    /// The value of a secret by its name: `Ok(None)` when it has none, and `Err` with the reason
    /// when it has one that cannot be read.
    pub secret: SecretSource<'a>,
}

impl Policy {
    /// Checks a file against the sandbox's rules, with the places it refers to from `context`. Every
    /// refusal is an [`Error`] with its code: `policy_invalid`, or `secret_missing` for a secret that
    /// has no value.
    pub fn from_file(file: PolicyFile, context: &Context<'_>) -> Result<Policy, Error> {
        let invalid = |problem| Err(Error::PolicyInvalid(problem));
        let image_digest = resolve_image_digest(file.image_digest, std::env::consts::ARCH)?;
        if file.memory_mib == 0 {
            return invalid(PolicyProblem::NoMemory);
        }
        if file.cpus == 0 {
            return invalid(PolicyProblem::NoCpus);
        }
        let mut grants = Vec::with_capacity(file.grants.len());
        for entry in file.grants {
            if entry.guest == ampoule_sandbox::WORKSPACE_GUEST_PATH {
                return invalid(PolicyProblem::GuestPath(entry.guest));
            }
            let host = expand(&entry.host, context.home).ok_or_else(|| {
                Error::PolicyInvalid(PolicyProblem::BadGrantPath(entry.host.clone()))
            })?;
            grants.push(Grant {
                host,
                guest: entry.guest,
                access: match entry.access {
                    AccessEntry::Ro => Access::ReadOnly,
                    AccessEntry::Rw => Access::ReadWrite,
                },
            });
        }
        let hosts = file
            .hosts
            .iter()
            .map(|name| HostRule::new(name))
            .collect::<Result<Vec<_>, _>>()?;
        let mut bindings = Vec::with_capacity(file.secrets.len());
        let mut secrets = Vec::with_capacity(file.secrets.len());
        for entry in file.secrets {
            let value = match (context.secret)(&entry.name) {
                Ok(Some(value)) => value,
                Ok(None) => return Err(Error::SecretMissing { name: entry.name }),
                Err(detail) => {
                    return invalid(PolicyProblem::SecretUnreadable {
                        name: entry.name,
                        detail,
                    })
                }
            };
            secrets.push(Secret::new(&entry.name, value)?);
            let hosts = entry
                .hosts
                .iter()
                .map(|name| Host::new(name))
                .collect::<Result<Vec<_>, _>>()?;
            bindings.push(SecretBinding {
                name: entry.name,
                hosts,
            });
        }
        let rules = EgressRules::new(hosts, bindings, secrets)?;
        if let Some(bad) = file
            .review
            .iter()
            .find(|pattern| pattern.trim().is_empty() || pattern.contains(['\n', '\r']))
        {
            return invalid(PolicyProblem::BadReviewPattern(bad.clone()));
        }
        let toolchains = toolchains_of(&file.toolchains)?;
        let proxy_port = file.proxy_port.unwrap_or(DEFAULT_PROXY_PORT);
        if proxy_port == 0 {
            return invalid(PolicyProblem::BadProxyPort(proxy_port));
        }
        let mut ports: Vec<u16> = vec![];
        for entry in &file.ports {
            let port = entry
                .strip_prefix("127.0.0.1:")
                .and_then(|p| p.parse::<u16>().ok())
                .filter(|p| {
                    ampoule_sandbox::host_port_allowed(*p, proxy_port) && !ports.contains(p)
                })
                .ok_or_else(|| Error::PolicyInvalid(PolicyProblem::BadPort(entry.clone())))?;
            ports.push(port);
        }
        let mut sockets: Vec<ampoule_sandbox::HostSocket> = vec![];
        for entry in &file.sockets {
            let path = expand(&entry.path, context.home).ok_or_else(|| {
                Error::PolicyInvalid(PolicyProblem::BadSocketPath(entry.path.clone()))
            })?;
            let taken = ports.contains(&entry.port)
                || sockets.iter().any(|socket| socket.port == entry.port);
            if !ampoule_sandbox::host_port_allowed(entry.port, proxy_port) || taken {
                return invalid(PolicyProblem::BadPort(format!(
                    "{} at port {}",
                    entry.path, entry.port
                )));
            }
            sockets.push(ampoule_sandbox::HostSocket {
                path,
                port: entry.port,
            });
        }
        Ok(Policy {
            sockets,
            ports,
            proxy_port,
            toolchains,
            review: file.review,
            image_digest,
            memory_mib: file.memory_mib,
            cpus: file.cpus,
            grants,
            rules,
        })
    }
}

/// The packs of a policy's `toolchains` list: each `TOOL@VERSION`, and one for each tool, since each
/// is mounted at `/toolchains/<tool>`. Whether the catalog has them is checked when they are fetched.
pub fn toolchains_of(list: &[String]) -> Result<Vec<ToolchainRef>, Error> {
    let mut refs: Vec<ToolchainRef> = vec![];
    for text in list {
        let reference = ToolchainRef::parse(text)
            .map_err(|_| Error::PolicyInvalid(PolicyProblem::BadToolchain(text.clone())))?;
        if refs.iter().any(|r| r.tool == reference.tool) {
            return Err(Error::PolicyInvalid(PolicyProblem::BadToolchain(
                text.clone(),
            )));
        }
        refs.push(reference);
    }
    Ok(refs)
}

/// The lock of the guest images this build was made with (ADR 3yj8): its `image-sha256` lines name
/// the `base` image of each architecture.
const IMAGE_LOCK: &str = include_str!("../../../image/lock");

/// The memory of the default policy's guest, in MiB (ADR 0023).
pub const DEFAULT_MEMORY_MIB: u32 = 2048;

/// The digest of the `base` image that this build's lock pins for `arch` (as Rust names it, such as
/// `aarch64`), or `None` when it pins none.
pub fn base_image_digest(arch: &str) -> Option<String> {
    IMAGE_LOCK.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["image-sha256", "base", lock_arch, digest] if *lock_arch == arch => {
                Some(digest.to_string())
            }
            _ => None,
        }
    })
}

/// The digest of the image a policy runs (ADR 0069): the one it names in `pinned`, else the `base`
/// image this build's lock pins for `arch`. With neither, `sandbox_unsupported`: the build has no
/// image for this architecture.
pub fn resolve_image_digest(pinned: Option<String>, arch: &str) -> Result<String, Error> {
    match pinned {
        Some(digest) => Ok(digest),
        None => base_image_digest(arch).ok_or(Error::SandboxUnsupported {
            reason: "no base image is pinned for this architecture, so a policy must name one",
        }),
    }
}

/// The archive of a base image that this build's lock pins (ADR 0028): what a run fetches when the
/// machine has no image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAsset {
    /// The image's tree digest, which the fetched tree must have.
    pub digest: String,
    /// Where the archive is fetched from.
    pub url: String,
    /// The archive's SHA-256.
    pub sha256: String,
}

/// The archive of the `base` image this build's lock pins for `arch`, with the image's digest, or
/// `None` when it pins none.
pub fn base_image_asset(arch: &str) -> Option<ImageAsset> {
    let digest = base_image_digest(arch)?;
    IMAGE_LOCK.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["image-asset", "base", lock_arch, url, sha] if *lock_arch == arch => {
                Some(ImageAsset {
                    digest: digest.clone(),
                    url: url.to_string(),
                    sha256: sha.to_string(),
                })
            }
            _ => None,
        }
    })
}

/// Where a run's policy comes from (ADR 0048), as a caller finds it: the file it was given, a
/// policy on standard input, the workspace's own, or the default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A file the caller named.
    File(PathBuf),
    /// Standard input, which carries the policy's text.
    StandardInput,
    /// The workspace's policy, `policy.toml` in ampoule's folder of the workspace.
    Workspace(PathBuf),
    /// The default policy ([`default_file`]).
    Default,
}

impl Source {
    /// Which policy a run reads: the file `given`; else standard input when `standard_input` says
    /// it carries the policy; else the workspace's file when there is one; else the default. Every
    /// caller asks this, so a command and another product give the same answer.
    pub fn find(
        given: Option<&Path>,
        standard_input: bool,
        workspace_file: Option<&Path>,
    ) -> Source {
        if let Some(given) = given {
            return Source::File(given.to_path_buf());
        }
        if standard_input {
            return Source::StandardInput;
        }
        match workspace_file.filter(|file| file.is_file()) {
            Some(file) => Source::Workspace(file.to_path_buf()),
            None => Source::Default,
        }
    }

    /// The lock of the policy's packs: the file beside it with the extension `lock` (ADR 0036), for
    /// a policy that is a file.
    pub fn lock(&self) -> Option<PathBuf> {
        match self {
            Source::File(path) | Source::Workspace(path) => {
                Some(ampoule_toolchain::lock_path(path))
            }
            Source::StandardInput | Source::Default => None,
        }
    }

    /// The name of the source, as the receipt gives it: `file`, `standard_input`, `workspace` or
    /// `default`.
    pub fn name(&self) -> &'static str {
        match self {
            Source::File(_) => "file",
            Source::StandardInput => "standard_input",
            Source::Workspace(_) => "workspace",
            Source::Default => "default",
        }
    }
}

/// The default policy as a file for a person to edit (ADR 0048): the default's values, then every
/// other field written out as a comment that says what it does. [`parse`] reads it as
/// [`default_file`].
pub fn default_text(arch: &str, processors: usize) -> Result<String, Error> {
    proposed_text(arch, processors, &Proposal::default())
}

/// The default policy's text, as [`default_text`], with what `proposal` holds: `toolchains` naming
/// its packs, each with a comment on the file that showed it (ADR 0051), and its hosts and secrets
/// written commented out, each with what showed it, so the user allows them by removing a `#`
/// (ADR 0067). An empty proposal gives [`default_text`].
pub fn proposed_text(arch: &str, processors: usize, proposal: &Proposal) -> Result<String, Error> {
    let file = default_file(arch, processors)?;
    Ok(format!(
        r#"# The policy of this workspace's runs in ampoule's VM sandbox (ADR 0048). Every field is
# described by `ampoule schema`, under input.

# image_digest = "{digest}"   # absent: the base image this build pins, which is this one now
memory_mib = {memory}            # the guest's memory
cpus = {cpus}                     # the guest's processors

{hosts}{toolchains}# ports = ["127.0.0.1:5432"]              # host loopback ports the guest reaches at its own 127.0.0.1
# review = ["dist/"]                      # reviewed and applied even though .gitignore covers it
# proxy_port = 3128                       # the guest's proxy port, 27631 when absent

# [[grants]]
# host = "~/vendor"      # absolute, or starting with ~/
# guest = "/vendor"
# access = "ro"          # or "rw"

{secrets}
# [[sockets]]
# path = "~/.local/run/db.sock"   # a host Unix socket
# port = 7000                     # reached in the guest at 127.0.0.1:7000
"#,
        digest = resolve_image_digest(file.image_digest, arch)?,
        memory = file.memory_mib,
        cpus = file.cpus,
        hosts = hosts_lines(proposal),
        toolchains = toolchains_lines(&proposal.toolchains),
        secrets = secrets_lines(&proposal.secrets),
    ))
}

/// The `hosts` line of a policy's text: an example when nothing is proposed, else every proposed
/// host on one commented line, after a comment naming what showed each (ADR 0067). Every host has
/// passed the core's rule and the remote's URL the safe set, so no line here ends early.
fn hosts_lines(proposal: &Proposal) -> String {
    let remote = proposal.git_remote.as_ref();
    let mut text = String::new();
    if let Some(port) = remote.and_then(|r| r.port_not_carried) {
        text.push_str(&format!(
            "# The project's git remote is on port {port}, which the relay does not carry (ADR 5z9p).\n"
        ));
    }
    if proposal.hosts.is_empty() {
        text.push_str("# hosts = [\"crates.io\", \"*.github.com\"]   # the hosts the relay allows; none by default\n");
        return text;
    }
    text.push_str("# Hosts proposed from the project (ADR 0067), not allowed until you remove the # of `hosts`:\n");
    let width = proposal
        .hosts
        .iter()
        .map(|h| h.host.as_str().len())
        .max()
        .unwrap_or(0);
    for h in &proposal.hosts {
        text.push_str(&format!(
            "#   {:width$}   {}\n",
            h.host.as_str(),
            h.note(remote)
        ));
    }
    if let Some(r) = remote.filter(|r| matches!(r.transport, Transport::Ssh | Transport::Git)) {
        match &r.https_url {
            Some(url) => text.push_str(&format!(
                "#   The remote is reached over {}, which the relay does not carry; in the guest use {url}\n",
                r.transport.name()
            )),
            None => text.push_str(&format!(
                "#   The remote is reached over {}, which the relay does not carry; in the guest use its https:// URL\n",
                r.transport.name()
            )),
        }
    }
    let list: Vec<String> = proposal
        .hosts
        .iter()
        .map(|h| format!("\"{}\"", h.host.as_str()))
        .collect();
    text.push_str(&format!("# hosts = [{}]\n", list.join(", ")));
    text
}

/// The `[[secrets]]` lines of a policy's text: an example when nothing is proposed, else each
/// proposed secret as a commented block (ADR 0067). Its value is never here.
fn secrets_lines(secrets: &[ProposedSecret]) -> String {
    if secrets.is_empty() {
        return "# [[secrets]]\n# name = \"TOKEN\"         # its value is in the system's keychain: ampoule secret set TOKEN\n# hosts = [\"crates.io\"]\n".to_string();
    }
    let mut text = String::new();
    for s in secrets {
        let hosts: Vec<String> = s
            .hosts
            .iter()
            .map(|h| format!("\"{}\"", h.as_str()))
            .collect();
        text.push_str(&format!(
            "# [[secrets]]            # proposed: a token for the git host; its value: ampoule secret set {name}\n# name = \"{name}\"\n# hosts = [{hosts}]   # each must be allowed in `hosts` too\n",
            name = s.name,
            hosts = hosts.join(", ")
        ));
    }
    text
}

/// The `toolchains` lines of a policy's text: commented out with an example when nothing was
/// detected, else the detected packs, one a line, with the file that showed each.
fn toolchains_lines(detected: &[Detected]) -> String {
    if detected.is_empty() {
        return "# toolchains = [\"rust@1.100.1\"]           # packs from the catalog; another version: `ampoule toolchain lock`\n".to_string();
    }
    let mut text = String::from("toolchains = [                           # packs from the catalog, found in the project (ADR 0051)\n");
    for d in detected {
        let note = match &d.pin_not_in_catalog {
            Some(pin) => format!(
                "from {}, which pins {pin}; the catalog has no such pack",
                d.file
            ),
            None => format!("from {}", d.file),
        };
        text.push_str(&format!("    \"{}\",   # {note}\n", d.reference()));
    }
    text.push_str("]\n");
    text
}

/// The default policy (ADR 0023): the workspace alone, no host, no secret, no `image_digest`, so
/// the `base` image this build pins for `arch` (ADR 0069), [`DEFAULT_MEMORY_MIB`] of memory, and
/// half of `processors`, at least 1 and at most 8. An architecture with no pinned base image has no
/// default: `sandbox_unsupported`.
pub fn default_file(arch: &str, processors: usize) -> Result<PolicyFile, Error> {
    if base_image_digest(arch).is_none() {
        return Err(Error::SandboxUnsupported {
            reason: "no base image is pinned for this architecture, so there is no default policy",
        });
    }
    Ok(PolicyFile {
        image_digest: None,
        memory_mib: DEFAULT_MEMORY_MIB,
        cpus: (processors / 2).clamp(1, 8) as u8,
        grants: vec![],
        hosts: vec![],
        secrets: vec![],
        review: vec![],
        toolchains: vec![],
        ports: vec![],
        proxy_port: None,
        sockets: vec![],
    })
}

/// A folder as the policy means it: absolute, or `~/` followed by a path under the home directory.
/// `None` for anything else, including a relative path, which depends on where the command runs.
fn expand(text: &str, home: &Path) -> Option<PathBuf> {
    if let Some(rest) = text.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    // ADR 0077: the product's own rule, the same on every system (ampoule-sandbox).
    ampoule_sandbox::is_absolute_text(text).then(|| PathBuf::from(text))
}

/// The JSON Schema of the policy file, as `ampoule schema` prints it. Its properties are the keys
/// [`parse`] reads, and it refuses the keys it does not (`additionalProperties` is false).
pub fn schema() -> serde_json::Value {
    // A host name as `Host::new` accepts it: labels of letters, digits and `-`, not starting or
    // ending with `-`, at most 63 characters each, joined by dots, 253 characters at most.
    let host = serde_json::json!({
        "type": "string",
        "maxLength": 253,
        "pattern": "^[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?(\\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*$"
    });
    // A host entry (ADR 0031, ADR 0032): a host name, `*.` followed by one, which allows every host under
    // it, or `*`, which allows every host.
    let host_entry = serde_json::json!({
        "type": "string",
        "maxLength": 255,
        "pattern": "^(\\*|(\\*\\.)?[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?(\\.[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*)$"
    });
    // Without `proxy_port`, the default proxy port may not be granted (ADR 0033). A `ports` entry
    // equal to a `proxy_port` the file sets is refused by the parser: the schema cannot compare two
    // fields' values.
    let default_proxy = format!("127.0.0.1:{DEFAULT_PROXY_PORT}");
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "ampoule sandbox policy (TOML)",
        "type": "object",
        "required": ["memory_mib", "cpus"],
        "additionalProperties": false,
        "if": {"not": {"required": ["proxy_port"]}},
        "then": {"properties": {"ports": {"not": {"contains": {"const": default_proxy}}}}},
        "properties": {
            "image_digest": {
                "type": "string",
                "pattern": "^[0-9a-f]{64}$",
                "description": "The digest of the guest image, as its build states it. Absent: the base image this build of ampoule pins for the machine's architecture, which follows ampoule when it is rebuilt (ADR 0069); an architecture with none is refused with sandbox_unsupported."
            },
            "memory_mib": {"type": "integer", "minimum": 1, "maximum": 4_294_967_295u64, "description": "The guest's memory, in MiB."},
            "cpus": {"type": "integer", "minimum": 1, "maximum": 255, "description": "The guest's processors."},
            "grants": {
                "type": "array",
                "default": [],
                "description": "Folders of the host the guest sees besides the workspace.",
                "items": {
                    "type": "object",
                    "required": ["host", "guest", "access"],
                    "additionalProperties": false,
                    "properties": {
                        "host": {"type": "string", "pattern": "^(/|~/)", "description": "Absolute, or starting with ~/."},
                        "guest": {"type": "string", "pattern": GUEST_PATH, "not": {"const": "/work"}, "description": "Where it is mounted in the guest: canonical and absolute, with no name `.` or `..`. Not /work, which is the workspace."},
                        "access": {"enum": ["ro", "rw"]}
                    }
                }
            },
            "hosts": {
                "type": "array",
                "default": [],
                "description": "The hosts the relay allows, and nothing else: a host name, a pattern `*.name` that allows every host under name at any depth (not name itself), or `*`, which allows every host and is the user's risk to take (ADR 0032). Private and special addresses are refused whatever the list says.",
                "items": host_entry
            },
            "ports": {
                "type": "array",
                "default": [],
                "description": "Ports of the host's loopback the guest may reach, at its own 127.0.0.1 and the same port, each 127.0.0.1:PORT, once; not 0, and not the guest's proxy port: proxy_port, or 27631 when it is absent (ADR 0030, ADR 0033). Everything that listens there is granted.",
                "items": {
                    "type": "string",
                    "pattern": "^127\\.0\\.0\\.1:([1-9][0-9]{0,3}|[1-5][0-9]{4}|6[0-4][0-9]{3}|65[0-4][0-9]{2}|655[0-2][0-9]|6553[0-5])$"
                },
                "uniqueItems": true
            },
            "sockets": {
                "type": "array",
                "default": [],
                "description": "Unix sockets of the host the guest may reach, each at its own 127.0.0.1 and the port given (ADR 0047). A port is not 0, not the proxy port, and not a port of `ports` or of another socket. Everything that serves on the socket is granted.",
                "items": {
                    "type": "object",
                    "required": ["path", "port"],
                    "additionalProperties": false,
                    "properties": {
                        "path": {"type": "string", "pattern": "^(/|~/)", "description": "The socket on the host: absolute, or starting with ~/."},
                        "port": {"type": "integer", "minimum": 1, "maximum": 65535}
                    }
                }
            },
            "proxy_port": {
                "type": "integer",
                "minimum": 1,
                "maximum": 65535,
                "default": DEFAULT_PROXY_PORT,
                "description": "The loopback port in the guest where commands' HTTP and HTTPS requests go to the relay, given to them as HTTP_PROXY and HTTPS_PROXY (ADR 0033). Set it only when a port the project needs in the guest is the default. No entry of ports may be it."
            },
            "toolchains": {
                "type": "array",
                "default": [],
                "description": "Toolchain packs the guest mounts read-only at /toolchains/<tool>, with their bin folders on PATH, each TOOL@VERSION with an exact version from the catalog, and one for each tool (ADR 0027). The host fetches a pack the first time.",
                "items": {"type": "string", "pattern": ampoule_toolchain::REFERENCE_PATTERN}
            },
            "review": {
                "type": "array",
                "default": [],
                "description": "Paths reviewed, and applied, even when the project's ignore files cover them, in the ignore files' syntax, such as dist/ or .env.example (ADR 0022). Without them, an ignored path a command changed is left out of the review and not applied.",
                "items": {"type": "string", "pattern": "^[^\\n\\r]*\\S[^\\n\\r]*$"}
            },
            "secrets": {
                "type": "array",
                "default": [],
                "description": "Secrets and the hosts each may be sent to. The value is not in this file.",
                "items": {
                    "type": "object",
                    "required": ["name", "hosts"],
                    "additionalProperties": false,
                    "properties": {
                        "name": {"type": "string", "pattern": "^[A-Za-z0-9_]+$"},
                        "hosts": {"type": "array", "items": host}
                    }
                }
            }
        }
    })
}

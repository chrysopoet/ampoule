//! The sandbox policy file: what a command may see and reach, written in TOML so a person
//! can read and review it. [`parse`] reads the file, and [`Policy::from_file`] checks it against the
//! sandbox's rules and gives the grants, the network rules and the sizes of a run. [`schema`]
//! describes the file as JSON Schema, from the same field names the parser reads.
//!
//! The file names no location and no environment variable. A grant's folder is absolute or starts
//! with `~/`; a secret's value is given by the caller, who reads it from wherever its product keeps
//! secrets.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

mod cargo_paths;
mod detect;
pub mod feedback;
pub mod preflight;
mod propose;
pub use cargo_paths::{cargo_grants, CargoGrants, ProposedGrant};
pub use detect::{
    default_version, detect, detect_in_dirs, ensure_toolchains, Detected, DEFAULT_VERSIONS,
};
pub use propose::{
    git_remote, propose, remote_of_config, GitRemote, HostReason, Proposal, ProposedHost,
    ProposedSecret, Transport, GIT_TOKEN,
};
use std::path::{Path, PathBuf};

use poet_sandbox::GUEST_PATH_PATTERN as GUEST_PATH;
use poet_sandbox::{
    Access, EgressRules, Error, Grant, Host, HostRule, NetworkSection, PolicyProblem, Secret,
    SecretBinding, DEFAULT_PROXY_PORT,
};
use poet_sandbox_packs::PackRef;
use serde::Deserialize;

/// The file as it is written, read by [`parse`]. Every key is required or defaulted as the schema
/// says, and an unknown key is refused. The network section, `hosts` and `secrets`, is
/// `poet-proxy`'s: read and checked by `poet_proxy_toml`, and held here as it was read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyFile {
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// Folders of the host the guest sees besides the workspace.
    #[serde(default)]
    pub grants: Vec<GrantEntry>,
    /// The network section: the hosts the relay allows, and the secrets, each with the hosts it may
    /// be sent to, without their values. [`parse`] takes it from the file before the other keys are
    /// read, so it is never read as a key of this struct.
    #[serde(skip)]
    pub network: NetworkSection,
    /// Paths reviewed even when the project's ignore rules cover them, in their syntax.
    #[serde(default)]
    pub review: Vec<String>,
    /// Paths the guest is never shown, in the ignore files' syntax.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Omit ignored project paths except those explicitly reviewed.
    #[serde(default)]
    pub skip_ignored: bool,
    /// The toolchain packs the guest mounts, each `TOOL@VERSION`.
    #[serde(default)]
    pub toolchains: Vec<String>,
    /// Ports of the host's loopback the guest may reach, each `127.0.0.1:PORT`.
    #[serde(default)]
    pub ports: Vec<String>,
    /// The guest's proxy port; [`DEFAULT_PROXY_PORT`] when absent.
    #[serde(default)]
    pub proxy_port: Option<u16>,
    /// Unix sockets of the host the guest may reach, each at a loopback port.
    #[serde(default)]
    pub sockets: Vec<SocketEntry>,
}

impl PolicyFile {
    /// Merges inline host rules and host-bound secret references into this policy's network
    /// section, checking every name and host against `poet-proxy`'s rules. Each secret entry names a
    /// secret (whose value is read later from the secret store, never given here) and the exact
    /// hosts it may be sent to; those exact hosts are added to the allowed hosts list if absent.
    /// Wildcards are permitted in `allow_hosts` and refused in `secrets`.
    pub fn apply_inline_grants(
        &mut self,
        allow_hosts: &[String],
        secrets: &[(String, Vec<String>)],
    ) -> Result<(), Error> {
        if allow_hosts.is_empty() && secrets.is_empty() {
            return Ok(());
        }
        let mut hosts = self.network.hosts().to_vec();
        for text in allow_hosts {
            let rule = HostRule::new(text)?;
            if !hosts.contains(&rule) {
                hosts.push(rule);
            }
        }
        let mut bindings = self.network.bindings().to_vec();
        for (name, raw_hosts) in secrets {
            if raw_hosts.is_empty() {
                return Err(Error::PolicyInvalid(PolicyProblem::Syntax(format!(
                    "secret '{name}' must bind to at least one host"
                ))));
            }
            let mut parsed_hosts = Vec::with_capacity(raw_hosts.len());
            for text in raw_hosts {
                let host = Host::new(text)?;
                let rule = HostRule::Name(host.clone());
                if !hosts.contains(&rule) {
                    hosts.push(rule);
                }
                if !parsed_hosts.contains(&host) {
                    parsed_hosts.push(host);
                }
            }
            if let Some(existing) = bindings.iter_mut().find(|b| b.name == *name) {
                for host in parsed_hosts {
                    if !existing.hosts.contains(&host) {
                        existing.hosts.push(host);
                    }
                }
            } else {
                bindings.push(SecretBinding {
                    name: name.clone(),
                    hosts: parsed_hosts,
                });
            }
        }
        self.network = NetworkSection::new(hosts, bindings)?;
        Ok(())
    }
}

/// A Unix socket of the host, and the guest's port it is reached at.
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

/// Reads the text of a policy file. A syntax error, an unknown key or a wrong kind of value is
/// [`PolicyProblem::Syntax`], with the place it was found. After `poet_proxy_toml::split`, validate
/// the caller's settings first. Then `validate` reports a network fault, its shape as
/// [`PolicyProblem::Syntax`], naming the key, and its rules as [`PolicyProblem::BadHost`],
/// [`PolicyProblem::BadSecretName`] or [`PolicyProblem::BindingOutsideHosts`]. No secret's value is
/// asked for here.
pub fn parse(text: &str) -> Result<PolicyFile, Error> {
    let syntax = |detail: String| Error::PolicyInvalid(PolicyProblem::Syntax(detail));
    let table: toml::Table = toml::from_str(text).map_err(|e| syntax(e.to_string()))?;
    let (table, network) = poet_proxy_toml::split(table);
    let mut file: PolicyFile = toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| syntax(e.to_string()))?;
    file.network = network.validate().map_err(|error| match error {
        poet_proxy_toml::Error::Syntax(detail) => syntax(detail),
        poet_proxy_toml::Error::Rule(rule) => Error::from(rule),
    })?;
    Ok(file)
}

/// A policy that the sandbox's rules accept: what a run is given.
#[derive(Debug)]
pub struct Policy {
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// The grants, with their folders made absolute.
    pub grants: Vec<Grant>,
    /// The network rules, with the secrets' values.
    pub rules: EgressRules,
    /// Paths reviewed even when ignored.
    pub review: Vec<String>,
    /// Paths the guest is never shown.
    pub skip: Vec<String>,
    /// Omit ignored project paths except those explicitly reviewed.
    pub skip_ignored: bool,
    /// The toolchain packs, one for each tool.
    pub toolchains: Vec<PackRef>,
    /// The host ports the guest may reach.
    pub ports: Vec<u16>,
    /// The guest's proxy port.
    pub proxy_port: u16,
    /// The host sockets the guest may reach.
    pub sockets: Vec<poet_sandbox::HostSocket>,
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
        if file.memory_mib == 0 {
            return invalid(PolicyProblem::NoMemory);
        }
        if file.cpus == 0 {
            return invalid(PolicyProblem::NoCpus);
        }
        let mut grants = Vec::with_capacity(file.grants.len());
        for entry in file.grants {
            if entry.guest == poet_sandbox::WORKSPACE_GUEST_PATH {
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
        // The section was checked by `poet-proxy` when it was read, so the store is asked only for the
        // values of secrets with valid names, bound to allowed hosts.
        let mut secrets = Vec::with_capacity(file.network.bindings().len());
        for binding in file.network.bindings() {
            let name = binding.name.clone();
            let value = match (context.secret)(&name) {
                Ok(Some(value)) => value,
                Ok(None) => return Err(Error::SecretMissing { name }),
                Err(detail) => return invalid(PolicyProblem::SecretUnreadable { name, detail }),
            };
            secrets.push(Secret::new(&name, value)?);
        }
        let rules: EgressRules = file.network.into_rules(secrets)?;
        if let Some(bad) = file
            .review
            .iter()
            .find(|pattern| pattern.trim().is_empty() || pattern.contains(['\n', '\r']))
        {
            return invalid(PolicyProblem::BadReviewPattern(bad.clone()));
        }
        if let Some(bad) = file
            .skip
            .iter()
            .find(|pattern| pattern.trim().is_empty() || pattern.contains(['\n', '\r']))
        {
            return invalid(PolicyProblem::BadSkipPattern(bad.clone()));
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
                .filter(|p| poet_sandbox::host_port_allowed(*p, proxy_port) && !ports.contains(p))
                .ok_or_else(|| Error::PolicyInvalid(PolicyProblem::BadPort(entry.clone())))?;
            ports.push(port);
        }
        let mut sockets: Vec<poet_sandbox::HostSocket> = vec![];
        for entry in &file.sockets {
            let path = expand(&entry.path, context.home).ok_or_else(|| {
                Error::PolicyInvalid(PolicyProblem::BadSocketPath(entry.path.clone()))
            })?;
            let taken = ports.contains(&entry.port)
                || sockets.iter().any(|socket| socket.port == entry.port);
            if !poet_sandbox::host_port_allowed(entry.port, proxy_port) || taken {
                return invalid(PolicyProblem::BadPort(format!(
                    "{} at port {}",
                    entry.path, entry.port
                )));
            }
            sockets.push(poet_sandbox::HostSocket {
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
            skip: file.skip,
            skip_ignored: file.skip_ignored,
            memory_mib: file.memory_mib,
            cpus: file.cpus,
            grants,
            rules,
        })
    }
}

/// The packs of a policy's `toolchains` list: each `KIND@VERSION`, a kind `poet-sandbox-packs`
/// serves at an exact version, and one for each kind, since each is mounted at `/toolchains/<kind>`.
/// Whether its installer builds that version is known when it is installed.
pub fn toolchains_of(list: &[String]) -> Result<Vec<PackRef>, Error> {
    let mut refs: Vec<PackRef> = vec![];
    for text in list {
        let reference = PackRef::parse(text)
            .map_err(|_| Error::PolicyInvalid(PolicyProblem::BadToolchain(text.clone())))?;
        if refs.iter().any(|r| r.kind == reference.kind) {
            return Err(Error::PolicyInvalid(PolicyProblem::BadToolchain(
                text.clone(),
            )));
        }
        refs.push(reference);
    }
    Ok(refs)
}

/// The memory of the default policy's guest, in MiB.
pub const DEFAULT_MEMORY_MIB: u32 = 4096;
/// Where a run's policy comes from, as a caller finds it: the file it was given, a
/// policy on standard input, the workspace's own, or the default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A file the caller named.
    File(PathBuf),
    /// Standard input, which carries the policy's text.
    StandardInput,
    /// The workspace's policy, `policy.toml` in `poet-sandbox`'s folder of the workspace.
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

    /// The lock of the policy's packs: the file beside it with the extension `lock`, for
    /// a policy that is a file.
    pub fn lock(&self) -> Option<PathBuf> {
        match self {
            Source::File(path) | Source::Workspace(path) => {
                Some(poet_sandbox_packs::lock_path(path))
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

/// The default policy as a file for a person to edit: the default's values, then every
/// other field written out as a comment that says what it does. [`parse`] reads it as
/// [`default_file`].
pub fn default_text(processors: usize) -> String {
    proposed_text(processors, &Proposal::default())
}

/// The default policy's text, as [`default_text`], with what `proposal` holds: `toolchains` naming
/// its packs, each with a comment on the file that showed it, and its hosts and secrets
/// written commented out, each with what showed it, so the user allows them by removing a `#`
///. An empty proposal gives [`default_text`].
pub fn proposed_text(processors: usize, proposal: &Proposal) -> String {
    let file = default_file(processors);
    format!(
        r#"# The policy of this workspace's runs in poet-sandbox's VM sandbox. Every field is
# described by `poet-sandbox schema`, under input.

memory_mib = {memory}            # the guest's memory
cpus = {cpus}                     # the guest's processors

{hosts}{toolchains}# ports = ["127.0.0.1:5432"]              # host loopback ports the guest reaches at its own 127.0.0.1
# review = ["dist/"]                      # reviewed and applied even though .gitignore covers it
# skip = ["repos/"]                       # never shown to the guest: not packed into its world
# skip_ignored = true                     # omit ignored inputs too, except review paths (default false)
# proxy_port = 3128                       # the guest's proxy port, 27631 when absent

{grants}
{secrets}
# [[sockets]]
# path = "~/.local/run/db.sock"   # a host Unix socket
# port = 7000                     # reached in the guest at 127.0.0.1:7000
"#,
        memory = file.memory_mib,
        cpus = file.cpus,
        hosts = hosts_lines(proposal),
        grants = grants_lines(proposal),
        toolchains = toolchains_lines(&proposal.toolchains),
        secrets = secrets_lines(&proposal.secrets),
    )
}

/// The `hosts` line of a policy's text: an example when nothing is proposed, else every proposed
/// host on one commented line, after a comment naming what showed each. Every host has
/// passed the core's rule and the remote's URL the safe set, so no line here ends early.
fn hosts_lines(proposal: &Proposal) -> String {
    let remote = proposal.git_remote.as_ref();
    let mut text = String::new();
    if let Some(port) = remote.and_then(|r| r.port_not_carried) {
        text.push_str(&format!(
            "# The project's git remote is on port {port}, which the relay does not carry.\n"
        ));
    }
    if proposal.hosts.is_empty() {
        let line = poet_proxy_toml::hosts_line(["crates.io", "*.github.com"]);
        text.push_str(&format!(
            "# {line}   # the hosts the relay allows; none by default\n"
        ));
        return text;
    }
    text.push_str(
        "# Hosts proposed from the project, not allowed until you remove the # of `hosts`:\n",
    );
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
    let line = poet_proxy_toml::hosts_line(proposal.hosts.iter().map(|h| h.host.as_str()));
    text.push_str(&format!("# {line}\n"));
    text
}

/// The `[[grants]]` lines of a policy's text: an example when nothing is proposed, else each
/// proposed folder as a commented block, after a comment naming the dependency that showed it. A
/// grant's folder is packed whole into the guest's world. A granted folder has passed the rule that
/// it holds no control character, quote or backslash; a dependency's name and a folder left out
/// are written escaped. So no line here ends early.
fn grants_lines(proposal: &Proposal) -> String {
    let mut text = String::new();
    if proposal.grants.is_empty() {
        text.push_str("# [[grants]]\n# host = \"~/vendor\"      # absolute, or starting with ~/\n# guest = \"/vendor\"\n# access = \"ro\"          # or \"rw\"\n");
    } else {
        text.push_str("# Folders proposed from the project's Cargo path dependencies, read only and not granted\n# until you remove the # of a block. Each is packed whole into the guest's world:\n");
    }
    for g in &proposal.grants {
        text.push_str(&format!(
            "# [[grants]]                  # path dependency {}\n# host = \"{}\"\n# guest = \"{}\"\n# access = \"ro\"\n",
            g.dependency.escape_debug(),
            g.host.display().to_string().replace('\\', "\\\\"),
            g.guest
        ));
    }
    for host in &proposal.grants_left_out {
        text.push_str(&format!(
            "# Not proposed: {}, whose place in the guest is not allowed or is taken by another folder.\n",
            host.display().to_string().escape_debug()
        ));
    }
    text
}

/// The `[[secrets]]` lines of a policy's text: an example when nothing is proposed, else each
/// proposed secret as a commented block. Its value is never here.
fn secrets_lines(secrets: &[ProposedSecret]) -> String {
    if secrets.is_empty() {
        let [header, name, hosts] = poet_proxy_toml::binding_lines("TOKEN", ["crates.io"]);
        return format!(
            "# {header}\n# {name}         # its value is in the system's keychain: poet-sandbox secret set TOKEN\n# {hosts}\n"
        );
    }
    let mut text = String::new();
    for s in secrets {
        let [header, name, hosts] =
            poet_proxy_toml::binding_lines(&s.name, s.hosts.iter().map(|h| h.as_str()));
        text.push_str(&format!(
            "# {header}            # proposed: a token for the git host; its value: poet-sandbox secret set {}\n# {name}\n# {hosts}   # each must be allowed in `hosts` too\n",
            s.name.escape_default()
        ));
    }
    text
}

/// The `toolchains` lines of a policy's text: commented out with an example when nothing was
/// detected, else the detected packs, one a line, with the file that showed each.
fn toolchains_lines(detected: &[Detected]) -> String {
    if detected.is_empty() {
        return "# toolchains = [\"rust@1.100.1\"]           # packs poet-sandbox-packs builds, KIND@VERSION; locked beside this file on first use\n".to_string();
    }
    let mut text = String::from(
        "toolchains = [                           # packs poet-sandbox-packs builds, found in the project; locked beside this file on first use\n",
    );
    for d in detected {
        let note = if d.pinned {
            format!("from {}, which pins it", d.file)
        } else if d.tool == "userland" {
            format!("from {}: the C compiler and linker rust calls", d.file)
        } else {
            format!("from {}, which pins no exact version", d.file)
        };
        text.push_str(&format!("    \"{}\",   # {note}\n", d.reference()));
    }
    text.push_str("]\n");
    text
}

/// The default policy: the workspace alone, no host, no secret, [`DEFAULT_MEMORY_MIB`] of memory,
/// and half of `processors`, at least 1 and at most 8.
pub fn default_file(processors: usize) -> PolicyFile {
    PolicyFile {
        memory_mib: DEFAULT_MEMORY_MIB,
        cpus: (processors / 2).clamp(1, 8) as u8,
        grants: vec![],
        network: NetworkSection::default(),
        review: vec![],
        skip: vec![],
        skip_ignored: false,
        toolchains: vec![],
        ports: vec![],
        proxy_port: None,
        sockets: vec![],
    }
}

/// The zero-config policy for `project`: the offline [`default_file`] plus any toolchains
/// auto-detected by [`detect`] when `detect_toolchains` is true.
pub fn zero_config_file(
    processors: usize,
    project: &Path,
    detect_toolchains: bool,
) -> (PolicyFile, Vec<Detected>) {
    zero_config_file_in_dirs(processors, &[project], detect_toolchains)
}

/// The zero-config policy scanning `folders` in priority order via [`detect_in_dirs`] when
/// `detect_toolchains` is true.
pub fn zero_config_file_in_dirs(
    processors: usize,
    folders: &[&Path],
    detect_toolchains: bool,
) -> (PolicyFile, Vec<Detected>) {
    let mut file = default_file(processors);
    let detected = if detect_toolchains {
        detect_in_dirs(folders)
    } else {
        Vec::new()
    };
    file.toolchains = detected.iter().map(Detected::reference).collect();
    (file, detected)
}

/// A folder as the policy means it: absolute, or `~/` followed by a path under the home directory.
/// `None` for anything else, including a relative path, which depends on where the command runs.
fn expand(text: &str, home: &Path) -> Option<PathBuf> {
    if let Some(rest) = text.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    // ADR 8d5k: the product's own rule, the same on every system (poet-sandbox).
    poet_sandbox::is_absolute_text(text).then(|| PathBuf::from(text))
}

/// The JSON Schema of the policy file, as `poet-sandbox schema` prints it. Its properties are the keys
/// [`parse`] reads, and it refuses the keys it does not (`additionalProperties` is false).
pub fn schema() -> serde_json::Value {
    // The network section's two keys are `poet-proxy`'s, with its own schema for them.
    let network = poet_proxy_toml::schema();
    let hosts = network["properties"]["hosts"].clone();
    let secrets = network["properties"]["secrets"].clone();
    // Without `proxy_port`, the default proxy port may not be granted. A `ports` entry
    // equal to a `proxy_port` the file sets is refused by the parser: the schema cannot compare two
    // fields' values.
    let default_proxy = format!("127.0.0.1:{DEFAULT_PROXY_PORT}");
    serde_json::json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "poet-sandbox policy (TOML)",
        "type": "object",
        "required": ["memory_mib", "cpus"],
        "additionalProperties": false,
        "if": {"not": {"required": ["proxy_port"]}},
        "then": {"properties": {"ports": {"not": {"contains": {"const": default_proxy}}}}},
        "properties": {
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
            "hosts": hosts,
            "ports": {
                "type": "array",
                "default": [],
                "description": "Ports of the host's loopback the guest may reach, at its own 127.0.0.1 and the same port, each 127.0.0.1:PORT, once; not 0, and not the guest's proxy port: proxy_port, or 27631 when it is absent. Everything that listens there is granted.",
                "items": {
                    "type": "string",
                    "pattern": "^127\\.0\\.0\\.1:([1-9][0-9]{0,3}|[1-5][0-9]{4}|6[0-4][0-9]{3}|65[0-4][0-9]{2}|655[0-2][0-9]|6553[0-5])$"
                },
                "uniqueItems": true
            },
            "sockets": {
                "type": "array",
                "default": [],
                "description": "Unix sockets of the host the guest may reach, each at its own 127.0.0.1 and the port given. A port is not 0, not the proxy port, and not a port of `ports` or of another socket. Everything that serves on the socket is granted.",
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
                "description": "The loopback port in the guest where commands' HTTP and HTTPS requests go to the relay, given to them as HTTP_PROXY and HTTPS_PROXY. Set it only when a port the project needs in the guest is the default. No entry of ports may be it."
            },
            "toolchains": {
                "type": "array",
                "default": [],
                "description": "Toolchain packs the guest mounts read-only at /toolchains/<kind>, with their bin folders on PATH, each KIND@VERSION: rust, node, go or python at an exact version, or the userland (a C compiler and linker) at its dated version, and one for each kind. `poet-sandbox-packs`'s installer builds a pack the first time, in a VM that reaches only the installer's hosts, and the lock beside the policy pins it by its digest.",
                "items": {"type": "string", "pattern": poet_sandbox_packs::REFERENCE_PATTERN}
            },
            "review": {
                "type": "array",
                "default": [],
                "description": "Paths reviewed, and applied, even when the project's ignore files cover them, in the ignore files' syntax, such as dist/ or .env.example. Without them, an ignored path a command changed is left out of the review and not applied.",
                "items": {"type": "string", "pattern": "^[^\\n\\r]*\\S[^\\n\\r]*$"}
            },
            "skip": {
                "type": "array",
                "default": [],
                "description": "Paths of the project the guest is never shown, in the ignore files' syntax, such as repos/ or *.bak: they are not packed into its world, so a folder too large for a world, or one the commands do not need, costs nothing. A folder the ignore files cover and a build tool tagged as a cache, such as cargo's target/, is left out without being listed, unless review names it.",
                "items": {"type": "string", "pattern": "^[^\\n\\r]*\\S[^\\n\\r]*$"}
            },
            "skip_ignored": {
                "type": "boolean",
                "default": false,
                "description": "Hide ignored project paths except review paths. Explicit skip takes precedence. Ignored build inputs may be needed."
            },
            "secrets": secrets
        }
    })
}

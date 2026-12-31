//! What a workspace's first policy proposes: the project's toolchains, the
//! registry hosts each one fetches from, the host of the project's git remote, and a token bound to
//! that host, and the folders outside the project that its Cargo path dependencies need. The
//! toolchains are written allowed; the hosts, the token and the folders are written commented out,
//! so nothing leaves the guest, and nothing of the host is shown to it, that the user did not write
//! down.
//!
//! The project's files are not trusted: a host passes the core's rule, and the remote's name and its
//! HTTPS form are kept only when every character is in a safe set, so nothing read from a project
//! can end a comment in the policy. A user name or password in a remote's URL is never kept.

use std::fs;
use std::path::{Path, PathBuf};

use poet_sandbox::Host;

use crate::cargo_paths::{cargo_grants, CargoGrants, ProposedGrant};
use crate::detect::{detect, Detected};

/// The secret a git token is proposed as, bound to the git host. Its value is never read here.
pub const GIT_TOKEN: &str = "GIT_TOKEN";

/// The hosts each tool's registry is reached at, checked on 2026-12-09, and what the
/// policy's comment calls them.
pub(crate) const REGISTRIES: &[(&str, &[&str], &str)] = &[
    (
        "rust",
        &["index.crates.io", "static.crates.io"],
        "cargo's registry",
    ),
    ("node", &["registry.npmjs.org"], "npm's registry"),
    (
        "go",
        &["proxy.golang.org", "sum.golang.org"],
        "Go's module proxy and checksum database",
    ),
    (
        "python",
        &["pypi.org", "files.pythonhosted.org"],
        "the Python Package Index",
    ),
];

/// The most bytes of a git configuration file that are read; a larger one names no remote.
const MAX_CONFIG_BYTES: u64 = 1 << 20;

/// What a first policy of a project proposes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Proposal {
    /// The toolchains, written allowed in `toolchains`.
    pub toolchains: Vec<Detected>,
    /// The hosts, each once, in the order of the toolchains and then the git remote; written
    /// commented out.
    pub hosts: Vec<ProposedHost>,
    /// The secrets, written commented out: a git token bound to the git host, when there is one.
    pub secrets: Vec<ProposedSecret>,
    /// The project's git remote, when it has one.
    pub git_remote: Option<GitRemote>,
    /// The read-only folders the project's Cargo path dependencies need, written commented out.
    pub grants: Vec<ProposedGrant>,
    /// The folders of path dependencies no grant is proposed for: their place in the guest is not
    /// allowed, or is taken.
    pub grants_left_out: Vec<PathBuf>,
}

/// A host the policy proposes, and what showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedHost {
    /// The host.
    pub host: Host,
    /// What showed it.
    pub reason: HostReason,
}

/// What showed a proposed host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostReason {
    /// A detected toolchain's registry.
    Registry {
        /// The kind, as `poet-sandbox-packs` names it.
        tool: String,
        /// The marker file that showed the tool.
        file: String,
    },
    /// The project's git remote.
    GitRemote,
}

impl ProposedHost {
    /// What showed the host, in a few words, as the policy's comment and the command say it.
    pub fn note(&self, remote: Option<&GitRemote>) -> String {
        match &self.reason {
            HostReason::Registry { tool, file } => {
                let name = REGISTRIES
                    .iter()
                    .find(|(t, _, _)| t == tool)
                    .map_or("the registry", |(_, _, name)| name);
                format!("{name}, for {tool} ({file})")
            }
            HostReason::GitRemote => match remote.and_then(|r| r.name.as_deref()) {
                Some(name) => format!("the git remote {name}"),
                None => "the git remote".to_string(),
            },
        }
    }
}

/// A secret the policy proposes, with the hosts it would be bound to. Its value is not here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedSecret {
    /// The secret's name.
    pub name: String,
    /// The hosts it would be bound to.
    pub hosts: Vec<Host>,
}

/// How a git remote is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// `https://`, which the relay carries on port 443.
    Https,
    /// `http://`, which the relay carries on port 80.
    Http,
    /// `ssh://`, or the short form `user@host:path`, which the relay does not carry.
    Ssh,
    /// `git://`, which the relay does not carry.
    Git,
    /// A local path or `file://`, which names no host.
    Local,
}

impl Transport {
    /// The transport's name, as the command's JSON gives it.
    pub fn name(self) -> &'static str {
        match self {
            Transport::Https => "https",
            Transport::Http => "http",
            Transport::Ssh => "ssh",
            Transport::Git => "git",
            Transport::Local => "local",
        }
    }
}

/// A project's git remote, as far as a policy needs it. It holds nothing unchecked from the URL:
/// no user name, no password, and no character outside the safe set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRemote {
    /// The remote's name, such as `origin`, when it is letters, digits and `-._`.
    pub name: Option<String>,
    /// How the remote is reached.
    pub transport: Transport,
    /// The host the policy proposes; `None` for a local remote, a host the core's rule refuses, or a
    /// port the relay does not carry.
    pub host: Option<Host>,
    /// The URL to use in the guest, when the remote's own cannot pass the relay (SSH, `git://`):
    /// `https://<host>/<path>`. `None` when it is not needed, or its path has a character outside the
    /// safe set.
    pub https_url: Option<String>,
    /// The port of an `https://` remote other than 443, or an `http://` one other than 80, which the
    /// relay does not carry, so no host is proposed.
    pub port_not_carried: Option<u16>,
}

impl GitRemote {
    /// Reads a remote's URL, in any form git takes. `None` for a URL of no known form
    /// (another scheme, an empty one). The result has no name.
    pub fn parse(url: &str) -> Option<GitRemote> {
        let url = url.trim();
        if url.is_empty() {
            return None;
        }
        let (transport, authority, path) = if let Some((scheme, rest)) = url.split_once("://") {
            let transport = match scheme.to_ascii_lowercase().as_str() {
                "https" => Transport::Https,
                "http" => Transport::Http,
                "ssh" | "git+ssh" | "ssh+git" => Transport::Ssh,
                "git" => Transport::Git,
                "file" => return Some(GitRemote::local()),
                _ => return None,
            };
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (transport, authority, path)
        } else if url.split('/').next().unwrap_or("").contains("::") {
            // A remote helper, `<transport>::<address>`, which no relay carries.
            return None;
        } else {
            // The short SSH form, `[user@]host:path`, when no `/` comes before the first `:` and the
            // host is not one letter (a Windows drive, which git reads as a local path).
            match url.split_once(':') {
                Some((before, path))
                    if !before.contains('/')
                        && before.rsplit('@').next().unwrap_or("").len() > 1 =>
                {
                    let host = before.rsplit('@').next().unwrap_or("");
                    return Some(GitRemote::with_host(Transport::Ssh, host, None, path));
                }
                _ => return Some(GitRemote::local()),
            }
        };
        let host_port = authority.rsplit('@').next().unwrap_or("");
        // A port that is not a number (such as part of an IPv6 literal) leaves no host.
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, "")) => (host, None),
            Some((host, port)) => match port.parse::<u16>() {
                Ok(port) => (host, Some(port)),
                Err(_) => ("", None),
            },
            None => (host_port, None),
        };
        Some(GitRemote::with_host(transport, host, port, path))
    }

    fn local() -> GitRemote {
        GitRemote {
            name: None,
            transport: Transport::Local,
            host: None,
            https_url: None,
            port_not_carried: None,
        }
    }

    fn with_host(transport: Transport, host: &str, port: Option<u16>, path: &str) -> GitRemote {
        let carried_port = match transport {
            Transport::Https => 443,
            Transport::Http => 80,
            _ => 0,
        };
        let port_not_carried = port.filter(|p| carried_port != 0 && *p != carried_port);
        let host = Host::new(host).ok().filter(|_| port_not_carried.is_none());
        let https_url = match (transport, &host) {
            (Transport::Ssh | Transport::Git, Some(host)) => {
                let path = path.trim_start_matches('/');
                safe(path).then(|| format!("https://{}/{path}", host.as_str()))
            }
            _ => None,
        };
        GitRemote {
            name: None,
            transport,
            host,
            https_url,
            port_not_carried,
        }
    }
}

/// Whether `text` is only letters, digits and `-._~/:%+`, so it can be written in a policy's comment.
fn safe(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~/:%+".contains(&b))
}

/// What a first policy of the project at `folder` proposes: its packs, and the registry and git
/// hosts and the git token, not allowed.
pub fn propose(folder: &Path) -> Proposal {
    let toolchains = detect(folder);
    let mut hosts: Vec<ProposedHost> = Vec::new();
    fn add(host: Host, reason: HostReason, hosts: &mut Vec<ProposedHost>) {
        if !hosts.iter().any(|h| h.host == host) {
            hosts.push(ProposedHost { host, reason });
        }
    }
    for d in &toolchains {
        let Some((_, names, _)) = REGISTRIES.iter().find(|(tool, _, _)| *tool == d.tool) else {
            continue;
        };
        for name in *names {
            let host = Host::new(name).expect("the table's hosts are valid");
            let reason = HostReason::Registry {
                tool: d.tool.clone(),
                file: d.file.clone(),
            };
            add(host, reason, &mut hosts);
        }
    }
    let git_remote = git_remote(folder);
    let mut secrets = Vec::new();
    if let Some(host) = git_remote.as_ref().and_then(|r| r.host.clone()) {
        add(host.clone(), HostReason::GitRemote, &mut hosts);
        secrets.push(ProposedSecret {
            name: GIT_TOKEN.to_string(),
            hosts: vec![host],
        });
    }
    let CargoGrants { grants, left_out } = cargo_grants(folder);
    Proposal {
        toolchains,
        hosts,
        secrets,
        git_remote,
        grants,
        grants_left_out: left_out,
    }
}

/// The project's git remote: `origin`, else the first remote of its configuration. `None` when the
/// project is not a git repository, or names no remote of a known form.
pub fn git_remote(folder: &Path) -> Option<GitRemote> {
    let text = read_capped(&git_config_path(folder)?)?;
    remote_of_config(&text)
}

/// The remote `origin` of a git configuration's text, else its first remote with a `url`.
pub fn remote_of_config(text: &str) -> Option<GitRemote> {
    let mut remotes: Vec<(String, String)> = Vec::new();
    let mut section: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = remote_section(line);
            continue;
        }
        let Some(name) = &section else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("url") && !remotes.iter().any(|(n, _)| n == name) {
            remotes.push((name.clone(), config_value(value)));
        }
    }
    let (name, url) = remotes
        .iter()
        .find(|(name, _)| name == "origin")
        .or_else(|| remotes.first())?;
    let mut remote = GitRemote::parse(url)?;
    remote.name = (!name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)))
    .then(|| name.clone());
    Some(remote)
}

/// The remote's name of a `[remote "name"]` header; `None` for another section.
fn remote_section(line: &str) -> Option<String> {
    let inner = line.strip_prefix('[')?.split(']').next()?.trim();
    let (kind, name) = inner.split_once(char::is_whitespace)?;
    if !kind.eq_ignore_ascii_case("remote") {
        return None;
    }
    Some(name.trim().trim_matches('"').to_string())
}

/// A configuration value: quoted, or up to a comment.
fn config_value(value: &str) -> String {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('"') {
        return rest.split('"').next().unwrap_or("").to_string();
    }
    let end = value
        .find([';', '#'])
        .filter(|&i| i > 0 && value.as_bytes()[i - 1].is_ascii_whitespace())
        .unwrap_or(value.len());
    value[..end].trim().to_string()
}

/// The configuration file of the git repository at `folder`: in `.git/`, in the folder a `.git`
/// file names (`gitdir:`), or in a worktree's common folder (`commondir`).
fn git_config_path(folder: &Path) -> Option<PathBuf> {
    let dot = folder.join(".git");
    let dir = if dot.is_dir() {
        dot
    } else {
        let text = read_capped(&dot)?;
        let named = text.lines().next()?.strip_prefix("gitdir:")?.trim();
        folder.join(named)
    };
    let common = match read_capped(&dir.join("commondir")) {
        Some(text) => dir.join(text.lines().next()?.trim()),
        None => dir,
    };
    Some(common.join("config"))
}

/// A small file's text; `None` when it is missing, larger than [`MAX_CONFIG_BYTES`], or not text.
fn read_capped(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(remote: &GitRemote) -> Option<&str> {
        remote.host.as_ref().map(Host::as_str)
    }

    #[test]
    fn each_form_of_url_gives_its_host_and_https_form() {
        let cases: [(&str, Transport, Option<&str>, Option<&str>); 9] = [
            (
                "https://github.com/o/r.git",
                Transport::Https,
                Some("github.com"),
                None,
            ),
            (
                "https://user:secret@GitLab.com:443/o/r",
                Transport::Https,
                Some("gitlab.com"),
                None,
            ),
            (
                "http://git.example.org/r",
                Transport::Http,
                Some("git.example.org"),
                None,
            ),
            (
                "git@github.com:o/r.git",
                Transport::Ssh,
                Some("github.com"),
                Some("https://github.com/o/r.git"),
            ),
            (
                "ssh://git@codeberg.org:2222/o/r.git",
                Transport::Ssh,
                Some("codeberg.org"),
                Some("https://codeberg.org/o/r.git"),
            ),
            (
                "git+ssh://host.example/r",
                Transport::Ssh,
                Some("host.example"),
                Some("https://host.example/r"),
            ),
            (
                "git://git.kernel.org/pub/x.git",
                Transport::Git,
                Some("git.kernel.org"),
                Some("https://git.kernel.org/pub/x.git"),
            ),
            ("/srv/git/r.git", Transport::Local, None, None),
            ("file:///srv/git/r.git", Transport::Local, None, None),
        ];
        for (url, transport, want_host, want_https) in cases {
            let remote = GitRemote::parse(url).unwrap();
            assert_eq!(remote.transport, transport, "{url}");
            assert_eq!(host(&remote), want_host, "{url}");
            assert_eq!(remote.https_url.as_deref(), want_https, "{url}");
            assert_eq!(remote.port_not_carried, None, "{url}");
        }
    }

    #[test]
    fn a_port_the_relay_does_not_carry_names_no_host() {
        let remote = GitRemote::parse("https://git.example.org:8443/r.git").unwrap();
        assert_eq!(remote.host, None);
        assert_eq!(remote.port_not_carried, Some(8443));
        let remote = GitRemote::parse("http://git.example.org:8080/r.git").unwrap();
        assert_eq!(remote.port_not_carried, Some(8080));
    }

    #[test]
    fn a_windows_drive_or_a_relative_path_is_local_and_another_scheme_is_unknown() {
        for url in ["C:/src/r", "c:\\src\\r", "../r.git", "./a:b"] {
            assert_eq!(
                GitRemote::parse(url).unwrap().transport,
                Transport::Local,
                "{url}"
            );
        }
        assert_eq!(GitRemote::parse("ext::sh -c x"), None);
        assert_eq!(GitRemote::parse("  "), None);
    }

    #[test]
    fn a_host_the_core_refuses_or_an_unsafe_path_is_left_out() {
        let remote = GitRemote::parse("https://[::1]/r").unwrap();
        assert_eq!(remote.host, None);
        let remote = GitRemote::parse("git@bad_host:o/r").unwrap();
        assert_eq!(remote.host, None);
        let remote = GitRemote::parse("git@github.com:o/r \"x\n").unwrap();
        assert_eq!(host(&remote), Some("github.com"));
        assert_eq!(remote.https_url, None);
    }

    #[test]
    fn origin_is_taken_before_the_first_remote() {
        let config = "[core]\n\turl = https://not.a.remote/x\n[remote \"upstream\"]\n\turl = https://up.example/r\n[Remote \"origin\"]\n\tURL = git@github.com:o/r.git ; mine\n\turl = https://second.example/r\n";
        let remote = remote_of_config(config).unwrap();
        assert_eq!(remote.name.as_deref(), Some("origin"));
        assert_eq!(host(&remote), Some("github.com"));
        let config = "[remote \"up stream\"]\n\turl = \"https://up.example/r\"\n";
        let remote = remote_of_config(config).unwrap();
        assert_eq!(host(&remote), Some("up.example"));
        assert_eq!(remote.name, None, "a name with a space is not written");
        assert_eq!(remote_of_config("[core]\n\tbare = false\n"), None);
    }

    #[test]
    fn a_git_file_and_a_worktrees_common_folder_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        fs::create_dir_all(main.join(".git/worktrees/w")).unwrap();
        fs::write(
            main.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/o/r\n",
        )
        .unwrap();
        fs::write(main.join(".git/worktrees/w/commondir"), "../..\n").unwrap();
        let worktree = dir.path().join("w");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", main.join(".git/worktrees/w").display()),
        )
        .unwrap();
        assert_eq!(
            git_remote(&worktree)
                .and_then(|r| r.host)
                .as_ref()
                .map(Host::as_str),
            Some("github.com")
        );
        assert_eq!(git_remote(dir.path()), None);
    }
}

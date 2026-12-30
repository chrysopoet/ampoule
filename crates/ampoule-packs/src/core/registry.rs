//! The hosts a project's build reaches for its dependencies, read from its registry settings and
//! its lock files (ADR zhyj).

use std::collections::BTreeSet;

use super::{Kind, ProjectFiles, Read};

/// Why the hosts of a project's registries could not be named. Each case names the file, never a
/// URL or a value from it, as a registry setting can hold a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// The file is there and could not be read.
    Unreadable {
        /// The file, as [`registry_files`] names it.
        file: String,
    },
    /// The file is not in its format: not UTF-8, TOML, JSON or the lines its tool reads.
    Unparsed {
        /// The file, as [`registry_files`] names it.
        file: String,
    },
    /// A registry's URL has no host potion can name: a scheme other than `https`, `http`, `ssh`
    /// or `git`, no host, or a host that is not a plain name.
    BadUrl {
        /// The file, as [`registry_files`] names it.
        file: String,
    },
    /// A registry's URL is taken from the environment (`${VARIABLE}` in `.npmrc`), which no file
    /// names.
    FromEnvironment {
        /// The file, as [`registry_files`] names it.
        file: String,
    },
    /// The Go proxy list starts with `direct`: each module is fetched from its own repository,
    /// whose host no file names.
    Direct,
}

/// The files that name a kind's registries, in the order they are read: settings first, then
/// lock files. Go has none: its proxy is the environment's `GOPROXY` ([`goproxy_hosts`]). The
/// userland has none: a build fetches nothing for it.
pub fn registry_files(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Rust => &[".cargo/config", ".cargo/config.toml", "Cargo.lock"],
        Kind::Node => &[".npmrc", "package-lock.json"],
        Kind::Python => &["pyproject.toml", "uv.lock"],
        Kind::Go | Kind::Userland => &[],
    }
}

/// The hosts a kind's tools reach with no setting of the project's. The userland's tools reach
/// none.
pub fn default_hosts(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Rust => &["index.crates.io", "static.crates.io"],
        Kind::Node => &["registry.npmjs.org"],
        Kind::Python => &["pypi.org", "files.pythonhosted.org"],
        Kind::Go => &["proxy.golang.org", "sum.golang.org"],
        Kind::Userland => &[],
    }
}

/// The hosts a build of the project reaches for the dependencies of `kind`, sorted and each once:
/// the registries its settings name, or the kind's [`default_hosts`] when they replace none, and
/// the hosts its lock file fetches from. A file that is missing names nothing. Credentials and
/// every other setting are never read.
pub fn registry_hosts(kind: Kind, files: &dyn ProjectFiles) -> Result<Vec<String>, RegistryError> {
    let mut hosts = Hosts::default();
    match kind {
        Kind::Rust => rust(files, &mut hosts)?,
        Kind::Node => node(files, &mut hosts)?,
        Kind::Python => python(files, &mut hosts)?,
        Kind::Go => hosts.defaults(Kind::Go),
        Kind::Userland => {}
    }
    Ok(hosts.0.into_iter().collect())
}

/// The hosts of a Go proxy list, the value of `GOPROXY`, sorted and each once. An empty value is
/// Go's own default. `off` names none. `direct` after a proxy is a fallback for a module the
/// proxies do not have, whose repository's host is not named; `direct` first is
/// [`RegistryError::Direct`]. The checksum database, `sum.golang.org` unless `GOSUMDB` says
/// otherwise, is not in the list.
pub fn goproxy_hosts(value: &str) -> Result<Vec<String>, RegistryError> {
    if value.trim().is_empty() {
        return Ok(vec!["proxy.golang.org".to_string()]);
    }
    let file = "GOPROXY";
    let mut hosts = Hosts::default();
    for entry in value.split([',', '|']).map(str::trim) {
        match entry {
            "off" => break,
            "direct" if hosts.0.is_empty() => return Err(RegistryError::Direct),
            "direct" => break,
            url => hosts.url(file, url)?,
        }
    }
    Ok(hosts.0.into_iter().collect())
}

#[derive(Default)]
struct Hosts(BTreeSet<String>);

impl Hosts {
    fn defaults(&mut self, kind: Kind) {
        self.0
            .extend(default_hosts(kind).iter().map(|h| h.to_string()));
    }

    fn url(&mut self, file: &str, url: &str) -> Result<(), RegistryError> {
        match host_of(url) {
            Some(host) => {
                self.0.insert(host);
                Ok(())
            }
            None => Err(RegistryError::BadUrl {
                file: file.to_string(),
            }),
        }
    }
}

/// The host of a registry URL, lowercase: `[sparse+|registry+|git+]scheme://[user@]host[:port]/…`.
fn host_of(url: &str) -> Option<String> {
    let url = ["sparse+", "registry+", "git+"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .unwrap_or(url);
    let (scheme, rest) = url.split_once("://")?;
    if !["https", "http", "ssh", "git"].contains(&scheme.to_ascii_lowercase().as_str()) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host.split_once(':').map_or(host, |(h, _)| h);
    let host = host.to_ascii_lowercase();
    let plain = !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    plain.then_some(host)
}

/// The text of `file`, or `None` when it is missing.
fn text(files: &dyn ProjectFiles, file: &str) -> Result<Option<String>, RegistryError> {
    match files.read(file) {
        Read::Missing => Ok(None),
        Read::Unreadable => Err(RegistryError::Unreadable {
            file: file.to_string(),
        }),
        Read::Bytes(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| unparsed(file)),
    }
}

fn unparsed(file: &str) -> RegistryError {
    RegistryError::Unparsed {
        file: file.to_string(),
    }
}

fn toml_of(files: &dyn ProjectFiles, file: &str) -> Result<Option<toml::Table>, RegistryError> {
    text(files, file)?
        .map(|t| t.parse::<toml::Table>().map_err(|_| unparsed(file)))
        .transpose()
}

/// crates.io's index, as a lock file names it in its git and its sparse form.
const CRATES_IO: [&str; 2] = [
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
];

fn rust(files: &dyn ProjectFiles, hosts: &mut Hosts) -> Result<(), RegistryError> {
    // Cargo takes `.cargo/config` when both are there.
    let mut config = None;
    for file in [".cargo/config", ".cargo/config.toml"] {
        if let Some(table) = toml_of(files, file)? {
            config = Some((file, table));
            break;
        }
    }
    let empty = toml::Table::new();
    let (file, table) = config.as_ref().map_or(("", &empty), |(f, t)| (*f, t));
    let section = |name: &str| table.get(name).and_then(|v| v.as_table());
    let sources = section("source");
    let registries = section("registries");
    let index_of = |name: &str| {
        registries
            .and_then(|r| r.get(name))
            .and_then(|r| r.get("index"))
    };
    // Follow `replace-with` from crates.io to the source that serves it.
    // A chain longer than any source table could hold without a loop is a loop.
    let mut name = "crates-io".to_string();
    let mut replaced = false;
    let mut served = false;
    for _ in 0..=sources.map_or(0, |s| s.len()) {
        let source = sources
            .and_then(|s| s.get(&name))
            .and_then(|s| s.as_table());
        if let Some(next) = source.and_then(|s| s.get("replace-with")) {
            name = next.as_str().ok_or_else(|| unparsed(file))?.to_string();
            replaced = true;
            continue;
        }
        served = true;
        if !replaced {
            hosts.defaults(Kind::Rust);
            break;
        }
        let url = match source {
            Some(s) => s.get("registry").or_else(|| s.get("git")),
            None => Some(index_of(&name).ok_or_else(|| unparsed(file))?),
        };
        // A `directory` or a `local-registry` source is on the disk, and reaches no host.
        if let Some(url) = url {
            hosts.url(file, url.as_str().ok_or_else(|| unparsed(file))?)?;
        }
        break;
    }
    if !served {
        return Err(unparsed(file));
    }
    for registry in registries.into_iter().flat_map(|r| r.values()) {
        if let Some(index) = registry.get("index") {
            hosts.url(file, index.as_str().ok_or_else(|| unparsed(file))?)?;
        }
    }
    let file = "Cargo.lock";
    let Some(lock) = toml_of(files, file)? else {
        return Ok(());
    };
    let packages = lock.get("package").and_then(|p| p.as_array());
    for package in packages.into_iter().flatten() {
        let Some(source) = package.get("source") else {
            continue;
        };
        let source = source.as_str().ok_or_else(|| unparsed(file))?;
        if !CRATES_IO.contains(&source) {
            hosts.url(file, source)?;
        }
    }
    Ok(())
}

fn node(files: &dyn ProjectFiles, hosts: &mut Hosts) -> Result<(), RegistryError> {
    let file = ".npmrc";
    let mut registry = None;
    for line in text(files, file)?.unwrap_or_default().lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_matches(['"', '\'']);
        let scoped = key.starts_with('@') && key.ends_with(":registry");
        if key != "registry" && !scoped {
            continue;
        }
        if value.contains("${") {
            return Err(RegistryError::FromEnvironment {
                file: file.to_string(),
            });
        }
        if scoped {
            hosts.url(file, value)?;
        } else {
            registry = Some(value.to_string());
        }
    }
    match registry {
        Some(url) => hosts.url(file, &url)?,
        None => hosts.defaults(Kind::Node),
    }
    let file = "package-lock.json";
    let Some(lock) = text(files, file)? else {
        return Ok(());
    };
    let lock: serde_json::Value = serde_json::from_str(&lock).map_err(|_| unparsed(file))?;
    resolved(&lock, file, hosts)
}

/// Every `resolved` URL in a `package-lock.json`, of any form: `packages` (forms 2 and 3) and
/// nested `dependencies` (form 1). A `file:` or a folder is on the disk, and reaches no host.
fn resolved(value: &serde_json::Value, file: &str, hosts: &mut Hosts) -> Result<(), RegistryError> {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                match (key.as_str(), value) {
                    ("resolved", serde_json::Value::String(url)) if url.contains("://") => {
                        hosts.url(file, url)?
                    }
                    ("resolved", _) => {}
                    _ => resolved(value, file, hosts)?,
                }
            }
            Ok(())
        }
        serde_json::Value::Array(items) => items.iter().try_for_each(|v| resolved(v, file, hosts)),
        _ => Ok(()),
    }
}

fn python(files: &dyn ProjectFiles, hosts: &mut Hosts) -> Result<(), RegistryError> {
    let file = "pyproject.toml";
    let project = toml_of(files, file)?.unwrap_or_default();
    let tool = project.get("tool");
    let mut pypi = true;
    let str_of = |v: &toml::Value| v.as_str().map(str::to_string).ok_or_else(|| unparsed(file));
    let uv = tool.and_then(|t| t.get("uv"));
    for index in uv
        .and_then(|u| u.get("index"))
        .and_then(|i| i.as_array())
        .into_iter()
        .flatten()
    {
        let url = index.get("url").ok_or_else(|| unparsed(file))?;
        hosts.url(file, &str_of(url)?)?;
        if index.get("default").and_then(|d| d.as_bool()) == Some(true) {
            pypi = false;
        }
    }
    if let Some(url) = uv.and_then(|u| u.get("index-url")) {
        hosts.url(file, &str_of(url)?)?;
        pypi = false;
    }
    for url in uv
        .and_then(|u| u.get("extra-index-url"))
        .and_then(|e| e.as_array())
        .into_iter()
        .flatten()
    {
        hosts.url(file, &str_of(url)?)?;
    }
    // A primary source of Poetry's turns PyPI off, unless PyPI is named as a source itself.
    let mut named_pypi = false;
    for source in tool
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("source"))
        .and_then(|s| s.as_array())
        .into_iter()
        .flatten()
    {
        let name = source.get("name").and_then(|n| n.as_str()).unwrap_or("");
        match source.get("url") {
            Some(url) => {
                hosts.url(file, &str_of(url)?)?;
                let priority = source.get("priority").and_then(|p| p.as_str());
                if matches!(priority, None | Some("primary")) {
                    pypi = false;
                }
            }
            None if name.eq_ignore_ascii_case("pypi") => named_pypi = true,
            None => return Err(unparsed(file)),
        }
    }
    if pypi || named_pypi {
        hosts.defaults(Kind::Python);
    }
    let file = "uv.lock";
    let Some(lock) = toml_of(files, file)? else {
        return Ok(());
    };
    for package in lock
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        let mut urls = Vec::new();
        if let Some(source) = package.get("source") {
            urls.extend(
                ["registry", "git", "url"]
                    .iter()
                    .filter_map(|k| source.get(*k)),
            );
        }
        urls.extend(package.get("sdist").and_then(|s| s.get("url")));
        let wheels = package.get("wheels").and_then(|w| w.as_array());
        urls.extend(wheels.into_iter().flatten().filter_map(|w| w.get("url")));
        for url in urls {
            let url = url.as_str().ok_or_else(|| unparsed(file))?;
            // A `registry` that is a folder on the disk reaches no host.
            if url.contains("://") {
                hosts.url(file, url)?;
            }
        }
    }
    Ok(())
}

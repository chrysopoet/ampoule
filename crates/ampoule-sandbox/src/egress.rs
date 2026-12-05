//! The network rules of a command's world (ADR 0004, ADR 0005): the hosts a guest may reach, the
//! secrets bound to hosts, and what each request decided. The rules are pure. An adapter that carries
//! requests asks them, and carries out their answer.

use std::fmt;
use std::io;
use std::path::Path;

use crate::{Error, PolicyProblem};

/// The longest host name the rules accept.
const MAX_HOST: usize = 253;

/// A host a guest may reach: lowercase, without a port.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Host(String);

impl Host {
    /// Checks and makes a host name: letters, digits, `-` and `.`, and labels that are not empty and
    /// do not start or end with `-`. A name is compared without case.
    pub fn new(name: &str) -> Result<Host, Error> {
        let lower = name.to_ascii_lowercase();
        let valid = !lower.is_empty()
            && lower.len() <= MAX_HOST
            && lower.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if valid {
            Ok(Host(lower))
        } else {
            Err(Error::PolicyInvalid(PolicyProblem::BadHost(
                name.to_string(),
            )))
        }
    }

    /// The host of a `Host` header value, which may carry a port. `None` when it is not a host the
    /// rules know, such as an IPv6 literal.
    pub fn from_header(value: &str) -> Option<Host> {
        let value = value.trim();
        let name = match value.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                name
            }
            _ => value,
        };
        Host::new(name).ok()
    }

    /// The host name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Host({})", self.0)
    }
}

/// The placeholder a guest holds in place of the secret `name` (ADR 0004). It is fixed, so it is
/// the same on every run, and holds nothing of the value.
pub fn placeholder_for(name: &str) -> String {
    format!("ampoule-placeholder-{name}")
}

/// A secret: a name the policy uses, and its real value. Its `Debug` never shows the value.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    name: String,
    value: Vec<u8>,
}

impl Secret {
    /// Makes a secret. The name is letters, digits and `_`; the value is not empty.
    pub fn new(name: &str, value: impl Into<Vec<u8>>) -> Result<Secret, Error> {
        let value = value.into();
        let valid_name =
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !valid_name {
            return Err(Error::PolicyInvalid(PolicyProblem::BadSecretName(
                name.to_string(),
            )));
        }
        if value.is_empty() {
            return Err(Error::PolicyInvalid(PolicyProblem::SecretEmpty(
                name.to_string(),
            )));
        }
        Ok(Secret {
            name: name.to_string(),
            value,
        })
    }

    /// The name of the secret.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The real value. Only the adapter that writes a request reads it.
    pub fn value(&self) -> &[u8] {
        &self.value
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secret({}, <redacted>)", self.name)
    }
}

/// A secret, and the hosts it may be sent to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretBinding {
    /// The name of the secret.
    pub name: String,
    /// The hosts it may be sent to. Other hosts never get its value.
    pub hosts: Vec<Host>,
}

/// What one request decided: the host and path (without the query), whether it was allowed, and how
/// many placeholders were replaced with real values. It holds no header and no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    /// The host the request was for.
    pub host: String,
    /// The port: the `Host` header's, or 80 for plain HTTP; the port of a tunnel (ADR 0010).
    pub port: u16,
    /// The path of the request, without its query. Empty for a tunnel, which has no path.
    pub path: String,
    /// Whether the host is allowed.
    pub allowed: bool,
    /// How many placeholders were replaced in the request's `Authorization` header.
    pub substitutions: usize,
}

/// The network rules of a world: which hosts it may reach, and which secrets go to which of them.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct EgressRules {
    hosts: Vec<Host>,
    bindings: Vec<SecretBinding>,
    secrets: Vec<Secret>,
}

impl EgressRules {
    /// Checks and makes the rules. Every bound secret must be given, and every host a secret is bound
    /// to must be an allowed host, so no secret can go to a host the rules do not allow.
    pub fn new(
        hosts: Vec<Host>,
        bindings: Vec<SecretBinding>,
        secrets: Vec<Secret>,
    ) -> Result<EgressRules, Error> {
        for binding in &bindings {
            if !secrets.iter().any(|secret| secret.name == binding.name) {
                return Err(Error::SecretMissing {
                    name: binding.name.clone(),
                });
            }
            for host in &binding.hosts {
                if !hosts.contains(host) {
                    return Err(Error::PolicyInvalid(PolicyProblem::BindingOutsideHosts {
                        secret: binding.name.clone(),
                        host: host.as_str().to_string(),
                    }));
                }
            }
        }
        Ok(EgressRules {
            hosts,
            bindings,
            secrets,
        })
    }

    /// The hosts the rules allow.
    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    /// The secret bindings: names and hosts, never values.
    pub fn bindings(&self) -> &[SecretBinding] {
        &self.bindings
    }

    /// The decision for a request to `host`, port `port`, for `path` (the query is not kept). The
    /// substitutions are counted by [`EgressRules::substitute`], which the adapter calls on the
    /// request it forwards.
    pub fn decide(&self, host: &Host, port: u16, path: &str) -> Decision {
        Decision {
            host: host.as_str().to_string(),
            port,
            path: path.split('?').next().unwrap_or("").to_string(),
            allowed: self.hosts.contains(host),
            substitutions: 0,
        }
    }

    /// The verdict on a tunnel (`CONNECT`) to `host` and `port` (ADR 0010). The first refusal that
    /// applies is the answer: a host not allowed, a port other than 443, or a host with a secret bound,
    /// which needs inspection that a tunnel does not have.
    pub fn tunnel(&self, host: &Host, port: u16) -> Tunnel {
        if !self.hosts.contains(host) {
            return Tunnel::NotAllowed;
        }
        if port != TUNNEL_PORT {
            return Tunnel::PortRefused;
        }
        if self
            .bindings
            .iter()
            .any(|binding| binding.hosts.contains(host))
        {
            return Tunnel::NeedsInspection;
        }
        Tunnel::Open
    }

    /// The decision for a tunnel: allowed exactly when [`EgressRules::tunnel`] says so. A tunnel has
    /// no path.
    pub fn tunnel_decision(&self, host: &Host, port: u16) -> Decision {
        Decision {
            host: host.as_str().to_string(),
            port,
            path: String::new(),
            allowed: self.tunnel(host, port) == Tunnel::Open,
            substitutions: 0,
        }
    }

    /// The body of the answer to a tunnel to a port other than 443.
    pub fn port_refused_body(host: &Host, port: u16) -> String {
        format!(
            "{{\"code\":\"egress_denied\",\"host\":\"{}\",\"port\":{port}}}",
            host.as_str()
        )
    }

    /// The body of the answer to a tunnel to a host that has a secret bound to it.
    pub fn inspection_body(host: &Host) -> String {
        format!(
            "{{\"code\":\"inspection_required\",\"host\":\"{}\"}}",
            host.as_str()
        )
    }

    /// The body of the answer to a request that was refused (ADR 0028): its code, the host, and the
    /// policy line that would allow it, or `null` when the host is allowed and a line cannot help.
    /// Host names need no escaping; the line's quotes are escaped.
    pub fn denied_body(&self, host: &Host) -> String {
        let line = if self.hosts.contains(host) {
            "null".to_string()
        } else {
            format!(
                "\"{}\"",
                self.hosts_line(std::slice::from_ref(host))
                    .replace('"', "\\\"")
            )
        };
        format!(
            "{{\"code\":\"egress_denied\",\"host\":\"{}\",\"policy_line\":{line}}}",
            host.as_str()
        )
    }

    /// The policy's `hosts` line with `adding` added after the hosts it has, each once, as TOML
    /// (ADR 0028): the line a user puts in place of theirs to allow those hosts.
    pub fn hosts_line(&self, adding: &[Host]) -> String {
        let mut hosts: Vec<&Host> = self.hosts.iter().collect();
        for host in adding {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        let names: Vec<String> = hosts
            .iter()
            .map(|host| format!("\"{}\"", host.as_str()))
            .collect();
        format!("hosts = [{}]", names.join(", "))
    }

    /// The hosts of refused `decisions` that the rules do not allow, each once, in order: the hosts
    /// a `hosts` line could allow. A refusal of an allowed host (a port, a mismatched header) is
    /// not one.
    pub fn refused_hosts(&self, decisions: &[Decision]) -> Vec<Host> {
        let mut hosts: Vec<Host> = vec![];
        for decision in decisions.iter().filter(|decision| !decision.allowed) {
            if let Ok(host) = Host::new(&decision.host) {
                if !self.hosts.contains(&host) && !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
        }
        hosts
    }

    /// The request head with each placeholder of a secret bound to `host` replaced by its real value,
    /// in the `Authorization` header only, and how many were replaced. A placeholder anywhere else, or
    /// for a host the secret is not bound to, is forwarded unchanged.
    pub fn substitute(&self, host: &Host, head: &[u8]) -> (Vec<u8>, usize) {
        let mut out = Vec::with_capacity(head.len());
        let mut count = 0;
        for line in head.split_inclusive(|byte| *byte == b'\n') {
            let is_authorization =
                line.len() >= 14 && line[..14].eq_ignore_ascii_case(b"authorization:");
            if !is_authorization {
                out.extend_from_slice(line);
                continue;
            }
            let mut line = line.to_vec();
            for binding in self
                .bindings
                .iter()
                .filter(|binding| binding.hosts.contains(host))
            {
                let Some(secret) = self
                    .secrets
                    .iter()
                    .find(|secret| secret.name == binding.name)
                else {
                    continue;
                };
                let (replaced, n) = replace_all(
                    &line,
                    placeholder_for(&binding.name).as_bytes(),
                    secret.value(),
                );
                line = replaced;
                count += n;
            }
            out.extend_from_slice(&line);
        }
        (out, count)
    }
}

fn replace_all(text: &[u8], from: &[u8], to: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(text.len());
    let (mut i, mut count) = (0, 0);
    while i < text.len() {
        if text[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
            count += 1;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    (out, count)
}

/// The port of a tunnel (`CONNECT`) that is allowed: HTTPS.
pub const TUNNEL_PORT: u16 = 443;

/// The verdict on a tunnel (ADR 0010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tunnel {
    /// The tunnel may be opened.
    Open,
    /// The host is not allowed.
    NotAllowed,
    /// The port is not 443.
    PortRefused,
    /// A secret is bound to the host, and only inspection could send it: a tunnel cannot.
    NeedsInspection,
}

/// The port that carries a guest's requests. An adapter opens a relay for a world's rules; the guest
/// reaches it at the relay's address, and nothing else on the host.
pub trait Egress {
    /// Opens a relay that enforces `rules`. Fails with [`Error::EgressFailed`] when it cannot listen.
    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error>;

    /// Opens a link to `port` on the host's `127.0.0.1` (ADR 0034). The core has decided the port
    /// is granted; the adapter only carries. Fails with [`Error::EgressFailed`] when it cannot
    /// listen.
    fn open_port(&self, port: u16) -> Result<Box<dyn PortLink>, Error>;
}

/// A link to a port of the host's loopback (ADR 0034): a Unix socket whose every connection is
/// carried to that port. Dropping it closes it.
pub trait PortLink: Send {
    /// The Unix socket the guest's connections come to.
    fn address(&self) -> &Path;
    /// Stops taking connections.
    fn close(self: Box<Self>);
}

/// The guest's proxy port, which a host port may not be (ADR 0005, ADR 0034).
pub const PROXY_PORT: u16 = 8080;

/// A relay that is open. Dropping it closes it.
pub trait Relay {
    /// The address the guest's requests come to: a Unix socket on the host.
    fn address(&self) -> &Path;

    /// The decisions taken so far, in the order they were taken.
    fn decisions(&self) -> Vec<Decision>;

    /// Closes the relay, waits for the requests in progress, and returns every decision.
    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error>;

    /// The certificate, in PEM, of the authority the relay inspects HTTPS with (ADR 0020), which the
    /// guest must trust; `None` for a relay that does not inspect.
    fn trust_anchor(&self) -> Option<String> {
        None
    }
}

/// The error an adapter gives when it cannot open a relay, from the system's error.
pub fn egress_failed(source: io::Error) -> Error {
    Error::EgressFailed(source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> Host {
        Host::new(name).unwrap()
    }

    fn token(hosts: &[&str]) -> EgressRules {
        EgressRules::new(
            hosts.iter().map(|h| host(h)).collect(),
            vec![SecretBinding {
                name: "TOKEN".into(),
                hosts: vec![host("api.example")],
            }],
            vec![Secret::new("TOKEN", "real-value").unwrap()],
        )
        .unwrap()
    }

    #[test]
    fn host_names_are_checked_and_compared_without_case() {
        assert_eq!(host("API.Example.com").as_str(), "api.example.com");
        for bad in [
            "",
            "a..b",
            "-a.b",
            "a-.b",
            "a b",
            "a/b",
            "é.com",
            &"a".repeat(254),
        ] {
            assert!(Host::new(bad).is_err(), "{bad:?} is a host");
        }
    }

    #[test]
    fn a_header_host_may_carry_a_port() {
        assert_eq!(
            Host::from_header("API.example:8443").unwrap().as_str(),
            "api.example"
        );
        assert_eq!(
            Host::from_header(" api.example ").unwrap().as_str(),
            "api.example"
        );
        assert!(Host::from_header("[::1]:80").is_none());
        assert!(Host::from_header("").is_none());
    }

    #[test]
    fn secrets_have_checked_names_and_values_that_never_print() {
        assert!(Secret::new("TOKEN_2", "v").is_ok());
        assert!(Secret::new("bad-name", "v").is_err());
        assert!(Secret::new("", "v").is_err());
        assert!(Secret::new("TOKEN", "").is_err());
        let secret = Secret::new("TOKEN", "hunter2").unwrap();
        assert_eq!(format!("{secret:?}"), "Secret(TOKEN, <redacted>)");
        assert!(!format!("{:?}", token(&["api.example"])).contains("hunter2"));
    }

    #[test]
    fn a_secret_cannot_go_to_a_host_the_rules_do_not_allow() {
        let bound = |hosts: Vec<Host>| {
            EgressRules::new(
                vec![host("open.example")],
                vec![SecretBinding {
                    name: "TOKEN".into(),
                    hosts,
                }],
                vec![Secret::new("TOKEN", "v").unwrap()],
            )
        };
        assert!(matches!(
            bound(vec![host("other.example")]),
            Err(Error::PolicyInvalid(
                PolicyProblem::BindingOutsideHosts { .. }
            ))
        ));
        assert!(bound(vec![host("open.example")]).is_ok());
    }

    #[test]
    fn a_binding_needs_its_secret() {
        let rules = EgressRules::new(
            vec![host("api.example")],
            vec![SecretBinding {
                name: "TOKEN".into(),
                hosts: vec![host("api.example")],
            }],
            vec![],
        );
        assert!(matches!(
            rules,
            Err(Error::SecretMissing { name }) if name == "TOKEN"
        ));
    }

    #[test]
    fn a_host_is_allowed_only_if_listed_and_the_query_is_not_kept() {
        let rules = token(&["api.example"]);
        let allowed = rules.decide(&host("API.example"), 80, "/v1/items?key=secret");
        assert_eq!(allowed.path, "/v1/items");
        assert!(allowed.allowed);
        assert!(!rules.decide(&host("evil.example"), 80, "/").allowed);
    }

    #[test]
    fn the_placeholder_is_replaced_for_a_bound_host_in_authorization_only() {
        let rules = token(&["api.example", "open.example"]);
        let head = b"GET / HTTP/1.1\r\nHost: api.example\r\nauthorization: Bearer ampoule-placeholder-TOKEN\r\nX-Other: ampoule-placeholder-TOKEN\r\n\r\n";
        let (out, count) = rules.substitute(&host("api.example"), head);
        assert_eq!(count, 1);
        assert_eq!(
            out,
            b"GET / HTTP/1.1\r\nHost: api.example\r\nauthorization: Bearer real-value\r\nX-Other: ampoule-placeholder-TOKEN\r\n\r\n".to_vec()
        );
    }

    #[test]
    fn a_placeholder_for_an_unbound_host_is_forwarded_unchanged() {
        let rules = token(&["api.example", "open.example"]);
        let head = b"GET / HTTP/1.1\r\nHost: open.example\r\nAuthorization: ampoule-placeholder-TOKEN\r\n\r\n";
        let (out, count) = rules.substitute(&host("open.example"), head);
        assert_eq!(count, 0);
        assert_eq!(out, head.to_vec());
    }

    #[test]
    fn every_placeholder_in_a_bound_authorization_header_is_replaced() {
        let rules = token(&["api.example"]);
        let head = b"Authorization: ampoule-placeholder-TOKEN ampoule-placeholder-TOKEN\r\n";
        let (out, count) = rules.substitute(&host("api.example"), head);
        assert_eq!(count, 2);
        assert_eq!(out, b"Authorization: real-value real-value\r\n".to_vec());
    }

    #[test]
    fn the_denied_body_names_the_host_its_code_and_the_line_that_allows_it() {
        let rules = token(&["api.example"]);
        assert_eq!(
            rules.denied_body(&host("evil.example")),
            "{\"code\":\"egress_denied\",\"host\":\"evil.example\",\"policy_line\":\"hosts = [\\\"api.example\\\", \\\"evil.example\\\"]\"}"
        );
        // An allowed host refused for another reason: no line helps.
        assert!(rules
            .denied_body(&host("api.example"))
            .ends_with("\"policy_line\":null}"));
    }

    #[test]
    fn the_hosts_line_adds_each_new_host_once_after_the_policys() {
        let rules = token(&["api.example"]);
        assert_eq!(
            rules.hosts_line(&[host("b.example"), host("api.example"), host("b.example")]),
            "hosts = [\"api.example\", \"b.example\"]"
        );
        let decision = |name: &str, allowed| Decision {
            host: name.into(),
            port: 80,
            path: "/".into(),
            allowed,
            substitutions: 0,
        };
        let refused = rules.refused_hosts(&[
            decision("x.example", false),
            decision("api.example", false),
            decision("x.example", false),
            decision("api.example", true),
        ]);
        assert_eq!(refused, [host("x.example")]);
    }

    #[test]
    fn a_tunnel_is_open_only_to_an_allowed_host_on_443_without_a_secret() {
        let rules = token(&["api.example", "open.example"]);
        assert_eq!(rules.tunnel(&host("open.example"), 443), Tunnel::Open);
        assert_eq!(rules.tunnel(&host("evil.example"), 443), Tunnel::NotAllowed);
        assert_eq!(
            rules.tunnel(&host("open.example"), 8443),
            Tunnel::PortRefused
        );
        // api.example has the secret bound to it, so it needs inspection, which a tunnel lacks.
        assert_eq!(
            rules.tunnel(&host("api.example"), 443),
            Tunnel::NeedsInspection
        );
    }

    #[test]
    fn the_first_refusal_that_applies_is_the_answer() {
        let rules = token(&["api.example"]);
        assert_eq!(
            rules.tunnel(&host("evil.example"), 8443),
            Tunnel::NotAllowed
        );
        assert_eq!(
            rules.tunnel(&host("api.example"), 8443),
            Tunnel::PortRefused
        );
    }

    #[test]
    fn a_tunnel_decision_has_its_port_and_no_path() {
        let rules = token(&["api.example", "open.example"]);
        let decision = rules.tunnel_decision(&host("open.example"), 443);
        assert_eq!(decision.port, 443);
        assert_eq!(decision.path, "");
        assert!(decision.allowed);
        assert!(!rules.tunnel_decision(&host("open.example"), 80).allowed);
    }

    #[test]
    fn the_refusals_of_a_tunnel_say_what_they_are() {
        assert_eq!(
            EgressRules::port_refused_body(&host("open.example"), 8443),
            "{\"code\":\"egress_denied\",\"host\":\"open.example\",\"port\":8443}"
        );
        assert_eq!(
            EgressRules::inspection_body(&host("api.example")),
            "{\"code\":\"inspection_required\",\"host\":\"api.example\"}"
        );
    }
}

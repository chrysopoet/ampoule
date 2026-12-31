//! Property and fuzz tests of the git remote parser (ADR p34v). A remote's URL comes from
//! the project's files, which are not trusted, and what the parser keeps is written into a policy's
//! comments. The seed and the number of cases are fixed, so every run checks the same inputs.

use poet_sandbox::{Host, NetworkSection};
use poet_sandbox_policy::{proposed_text, GitRemote, Proposal, Transport};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn config() -> Config {
    Config {
        cases: 2048,
        rng_seed: RngSeed::Fixed(0x7265_6d6f_7465),
        failure_persistence: None,
        ..Config::default()
    }
}

fn host() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{0,10}[a-z0-9](\\.[a-z][a-z0-9]{0,8}){1,3}"
}

/// A user name and a password with a marker, so the test can look for them in the result.
fn credential() -> impl Strategy<Value = (String, String)> {
    ("[a-z]{3,8}", "[A-Za-z0-9]{6,16}").prop_map(|(u, p)| (format!("usr{u}"), format!("pw{p}")))
}

fn path() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9._-]{1,12}(/[a-zA-Z0-9._-]{1,12}){0,3}"
}

/// Every text a remote can leave in a policy or the command's output.
fn kept(remote: &GitRemote) -> String {
    format!(
        "{:?} {:?} {:?}",
        remote.name,
        remote.host.as_ref().map(Host::as_str),
        remote.https_url
    )
}

/// The policy text a remote gives, with the remote's host proposed when it has one.
fn text_of(remote: GitRemote) -> String {
    let hosts = remote
        .host
        .clone()
        .map(|host| poet_sandbox_policy::ProposedHost {
            host,
            reason: poet_sandbox_policy::HostReason::GitRemote,
        })
        .into_iter()
        .collect();
    let proposal = Proposal {
        hosts,
        git_remote: Some(remote),
        ..Default::default()
    };
    proposed_text(4, &proposal)
}

proptest! {
    #![proptest_config(config())]

    /// Random text never panics, a host it gives passes the core's rule, and a policy written
    /// from it parses and allows no host.
    #[test]
    fn random_text_never_panics_and_keeps_only_checked_text(url in "\\PC{0,80}") {
        if let Some(remote) = GitRemote::parse(&url) {
            if let Some(host) = &remote.host {
                prop_assert!(Host::new(host.as_str()).is_ok());
            }
            if let Some(https) = &remote.https_url {
                prop_assert!(!https.contains(['\n', '\r', '"', '#', ' ', '@']), "{https:?}");
            }
            let file = poet_sandbox_policy::parse(&text_of(remote)).unwrap();
            prop_assert!(file.network == NetworkSection::default());
        }
    }

    /// A configuration of random text never panics, and what it names is checked the same way.
    #[test]
    fn a_random_configuration_never_panics(text in "(\\[remote \"[a-z\" ]{0,8}\"\\]\n|\\turl = \\PC{0,40}\n|\\PC{0,30}\n){0,6}") {
        if let Some(remote) = poet_sandbox_policy::remote_of_config(&text) {
            let file = poet_sandbox_policy::parse(&text_of(remote)).unwrap();
            prop_assert!(file.network.hosts().is_empty());
        }
    }

    /// A valid remote with credentials, in each form, gives its host and never its user or password.
    #[test]
    fn credentials_are_never_kept(
        host in host(),
        (user, password) in credential(),
        path in path(),
        port in 1u16..,
        form in 0usize..5,
    ) {
        let (url, transport) = match form {
            0 => (format!("https://{user}:{password}@{host}/{path}"), Transport::Https),
            1 => (format!("https://{user}@{host}:443/{path}"), Transport::Https),
            2 => (format!("ssh://{user}:{password}@{host}:{port}/{path}"), Transport::Ssh),
            3 => (format!("{user}@{host}:{path}"), Transport::Ssh),
            _ => (format!("git://{host}/{path}"), Transport::Git),
        };
        let remote = GitRemote::parse(&url).unwrap();
        prop_assert_eq!(remote.transport, transport);
        prop_assert_eq!(remote.host.as_ref().map(Host::as_str), Some(host.as_str()));
        let kept = kept(&remote);
        prop_assert!(!kept.contains(&user) && !kept.contains(&password), "{}", kept);
        if transport != Transport::Https {
            let expected = format!("https://{host}/{path}");
            prop_assert_eq!(remote.https_url.as_deref(), Some(expected.as_str()));
        }
        let text = text_of(remote);
        prop_assert!(!text.contains(&user) && !text.contains(&password));
        prop_assert!(poet_sandbox_policy::parse(&text).unwrap().network.hosts().is_empty());
    }

    /// Altered valid remotes (a byte changed, cut short, a newline or quote put in) never panic and
    /// never end a comment in the policy.
    #[test]
    fn altered_remotes_never_end_a_comment(
        host in host(),
        path in path(),
        at in 0usize..60,
        insert in prop::sample::select(vec!["\n", "\"", "\r\n[x]\nhosts = [\"*\"]\n", "#", "]", "@"]),
    ) {
        let url = format!("git@{host}:{path}");
        let cut = at.min(url.len());
        let altered = format!("{}{insert}{}", &url[..cut], &url[cut..]);
        if let Some(remote) = GitRemote::parse(&altered) {
            let file = poet_sandbox_policy::parse(&text_of(remote)).unwrap();
            prop_assert!(file.network == NetworkSection::default());
        }
    }
}

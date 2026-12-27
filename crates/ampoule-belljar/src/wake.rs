//! Host-side admission for a paused client that needs one credential.
use ampoule_sandbox::{EgressRules, Host, HostRule, SecretBinding};
use std::time::Instant;

/// Resolve current authority for a trusted host and binding before dispatch.
/// Missing, expired or narrowed authority skips the callback. The callback
/// receives only the requested binding, never the saved world's policy.
///
/// The caller coordinates updates through dispatch, keeps the rules outside
/// the guest, and handles revocation or expiry during an active operation.
pub fn dispatch<T>(
    host: &Host,
    name: &str,
    current: impl FnOnce() -> Option<(Instant, EgressRules)>,
    start: impl FnOnce(EgressRules) -> T,
) -> Option<T> {
    let (until, rules) = current()?;
    let secret = rules.bound_secret(host, name)?;
    let scoped = EgressRules::new(
        vec![HostRule::Name(host.clone())],
        vec![SecretBinding {
            name: name.into(),
            hosts: vec![host.clone()],
        }],
        vec![secret.clone()],
    )
    .ok()?;
    (Instant::now() < until).then(|| start(scoped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampoule_sandbox::Secret;
    use std::time::Duration;

    #[test]
    fn only_a_current_exact_binding_can_dispatch() {
        let host = Host::new("stand-in.test").unwrap();
        let other = Host::new("other.test").unwrap();
        let rules = EgressRules::new(
            vec![HostRule::Name(host.clone()), HostRule::Name(other)],
            vec![SecretBinding {
                name: "TOKEN".into(),
                hosts: vec![host.clone()],
            }],
            vec![Secret::new("TOKEN", "dummy").unwrap()],
        )
        .unwrap();
        let later = Instant::now() + Duration::from_secs(60);
        let refuse = |_| panic!("unexpected dispatch");
        assert!(dispatch(&host, "TOKEN", || None, refuse).is_none());
        let expired = || Some((Instant::now(), rules.clone()));
        assert!(dispatch(&host, "TOKEN", expired, refuse).is_none());
        let active = || Some((later, rules.clone()));
        assert!(dispatch(&host, "OTHER", active, refuse).is_none());
        let allowed = dispatch(&host, "TOKEN", active, |scope| scope).unwrap();
        assert_eq!(allowed.hosts(), &[HostRule::Name(host)]);
    }
}

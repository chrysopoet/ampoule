use poet_sandbox::Host;
use poet_sandbox_policy::feedback::{Action, Live, Reason, Refusal, Session};
use poet_sandbox_policy::parse;

const LIVE: Live = Live {
    session: 11,
    revision: 4,
    now: 1,
};

#[test]
fn explicit_skip_and_missing_host_offer_exactly_one_exception() {
    let policy = parse("memory_mib=512\ncpus=1\nskip=['private/', '*.tmp', '!public.tmp']\nhosts=['*.example.org']").unwrap();
    let mut session = Session::new(&policy, LIVE, 10);
    for (action, reason) in [
        (Action::Read("private/note".into()), Reason::Skip),
        (
            Action::Contact(Host::new("other.example").unwrap()),
            Reason::MissingHost,
        ),
    ] {
        let sent = session
            .review(
                action.clone(),
                || Some(LIVE),
                |shown, why| {
                    assert_eq!(shown, &action);
                    assert_eq!(why, reason);
                    true
                },
                Clone::clone,
            )
            .unwrap();
        assert_eq!(sent, action);
        assert_eq!(
            session.review(action, || Some(LIVE), |_, _| panic!(), |_| ()),
            Err(Refusal::Repeated)
        );
    }
    for action in [
        Action::Read("public.tmp".into()),
        Action::Read("private/../public".into()),
        Action::Read("/private/file".into()),
        Action::Contact(Host::new("ok.example.org").unwrap()),
    ] {
        assert_eq!(
            session.review(action, || Some(LIVE), |_, _| panic!(), |_| ()),
            Err(Refusal::Unsupported)
        );
    }
    assert_eq!(policy.network.hosts().len(), 1);
    assert_eq!(policy.skip.len(), 3);
}

#[test]
fn incomplete_external_identifiers_and_expired_offers_never_reach_review() {
    let policy = parse("memory_mib=512\ncpus=1").unwrap();
    let host = Host::new("other.example").unwrap();
    let mut session = Session::new(&policy, LIVE, 10);
    for action in [
        Action::Push {
            host: host.clone(),
            repository: "repo".into(),
            branch: "main".into(),
            commit: "0".repeat(40),
        },
        Action::Publish {
            host: host.clone(),
            artifact: "pkg".into(),
            digest: "latest".into(),
        },
    ] {
        assert_eq!(
            session.review(action, || Some(LIVE), |_, _| panic!(), |_| ()),
            Err(Refusal::Unsupported)
        );
    }
    assert_eq!(
        session.review(
            Action::Contact(host),
            || Some(Live { now: 10, ..LIVE }),
            |_, _| panic!(),
            |_| ()
        ),
        Err(Refusal::Stale)
    );
}

#[test]
fn cancelling_or_losing_authority_during_review_sends_nothing() {
    let policy = parse("memory_mib=512\ncpus=1\nhosts=['git.example']").unwrap();
    let host = Host::new("git.example").unwrap();
    let push = Action::Push {
        host: host.clone(),
        repository: "team/project".into(),
        branch: "main".into(),
        commit: "a".repeat(40),
    };
    let publish = Action::Publish {
        host,
        artifact: "release/pkg".into(),
        digest: "b".repeat(64),
    };
    for action in [push, publish] {
        let mut sent = Vec::new();
        let mut session = Session::new(&policy, LIVE, 10);
        let result = session.review(
            action.clone(),
            || Some(LIVE),
            |shown, reason| {
                assert_eq!(shown, &action);
                assert_eq!(reason, Reason::ExternalWrite);
                false
            },
            |approved| sent.push(approved.clone()),
        );
        assert_eq!(result, Err(Refusal::Cancelled));
        assert_eq!(
            session.review(
                action.clone(),
                || Some(LIVE),
                |_, _| true,
                |a| sent.push(a.clone())
            ),
            Err(Refusal::Repeated)
        );
        for next in [
            None,
            Some(Live {
                session: 12,
                ..LIVE
            }),
            Some(Live {
                revision: 5,
                ..LIVE
            }),
            Some(Live { now: 10, ..LIVE }),
            Some(Live { now: 0, ..LIVE }),
        ] {
            let mut authority = [Some(LIVE), next].into_iter();
            let result = Session::new(&policy, LIVE, 10).review(
                action.clone(),
                || authority.next().unwrap(),
                |_, _| true,
                |a| sent.push(a.clone()),
            );
            assert_eq!(result, Err(Refusal::Stale));
        }
        assert!(sent.is_empty());
        Session::new(&policy, LIVE, 10)
            .review(
                action.clone(),
                || Some(LIVE),
                |_, _| true,
                |a| sent.push(a.clone()),
            )
            .unwrap();
        assert_eq!(sent, [action]);
    }
}

//! Paired launch, policy, workspace, layer and destination controls.
use ampoule_sandbox::{GuestExit, HostRule, NetworkSection};
use ampoule_vm::effects::{Action, Grant};
use ampoule_vm::review::{Failure, Named};

#[test]
#[ignore = "needs the userland pack and signed Belljar runner"]
fn exact_effects_refuse_missing_wider_and_revoked_steps() {
    let dir = tempfile::tempdir().unwrap();
    let (vm, project, _) = super::composed(dir.path());
    let project = project.canonicalize().unwrap();
    std::fs::write(project.join("input"), "original").unwrap();
    std::os::unix::fs::symlink("input", project.join("alias")).unwrap();
    let prepare = |hosts: &[&str]| {
        let mut policy = ampoule_policy::default_file(2);
        policy.network = NetworkSection::new(
            hosts
                .iter()
                .map(|name| HostRule::new(name).unwrap())
                .collect(),
            vec![],
        )
        .unwrap();
        vm.prepare(&project, policy, &super::Source::Default, &|_| {})
            .unwrap()
    };
    let grant = Grant {
        step: 7,
        revision: 42,
        workspace: project.clone(),
        launch: "/usr/bin/cat".into(),
        action: Action::Read("input".into()),
    };
    let mut seeded = prepare(&[]);
    seeded.add_seed("target", "0".repeat(64));
    assert!(matches!(
        Named::open(&vm, "review".into(), seeded),
        Err(Failure::Unsupported)
    ));
    assert!(vm
        .scoped_step(prepare(&[]), &grant, || None)
        .unwrap()
        .is_none());
    let mut newer = grant.clone();
    newer.revision += 1;
    let mut checks = 0;
    assert!(vm
        .scoped_step(prepare(&[]), &grant, || {
            checks += 1;
            Some(if checks == 1 {
                grant.clone()
            } else {
                newer.clone()
            })
        })
        .unwrap()
        .is_none());
    assert_eq!(checks, 2);
    assert!(vm
        .scoped_step(prepare(&[]), &grant, || Some(newer.clone()))
        .unwrap()
        .is_none());
    let refuse = |candidate: Grant, hosts: &[&str]| {
        let mut checks = 0;
        assert!(vm
            .scoped_step(prepare(hosts), &candidate, || {
                checks += 1;
                Some(candidate.clone())
            })
            .unwrap()
            .is_none());
        assert_eq!(checks, 1);
    };
    for path in ["../input", "alias", "."] {
        refuse(
            Grant {
                action: Action::Read(path.into()),
                ..grant.clone()
            },
            &[],
        );
    }
    refuse(
        Grant {
            launch: "/bin/sh".into(),
            ..grant.clone()
        },
        &[],
    );
    let fetch = Grant {
        launch: "/usr/bin/wget".into(),
        action: Action::Fetch("build.invalid".into()),
        ..grant.clone()
    };
    refuse(fetch.clone(), &["other.invalid"]);
    refuse(fetch, &["build.invalid", "other.invalid"]);
    let (out, receipt) = vm
        .scoped_step(prepare(&[]), &grant, || Some(grant.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(out.exit, GuestExit::Code(0));
    assert_eq!(out.stdout, b"original");
    assert!(receipt.policy.as_deref().unwrap().ends_with("/v1/42/7"));
    let json = vm.receipt_json(&receipt).unwrap();
    let signature = vm.sign(&json).unwrap();
    let mut document = serde_json::json!({"receipt": json, "signature": signature});
    ampoule_receipt::verify(&document).unwrap();
    document["receipt"]["policy"] = serde_json::json!("file/v1/43/7");
    assert!(ampoule_receipt::verify(&document).is_err());
    let write = Grant {
        step: 8,
        launch: "/usr/bin/touch".into(),
        action: Action::Create("new".into()),
        ..grant.clone()
    };
    assert!(vm
        .scoped_step(prepare(&[]), &write, || Some(grant.clone()))
        .unwrap()
        .is_none());
    let (out, receipt) = vm
        .scoped_step(prepare(&[]), &write, || Some(write.clone()))
        .unwrap()
        .unwrap();
    assert_eq!(out.exit, GuestExit::Code(0), "{out:?}");
    assert!(receipt.applied.is_empty());
    assert_eq!(
        receipt.changeset.added,
        [ampoule_sandbox::Change::file("new")]
    );
    assert!(!project.join("new").exists());
    assert_eq!(std::fs::read(project.join("input")).unwrap(), b"original");
}

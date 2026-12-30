//! The network of the install world: the policy each of potion's plans runs under allows the hosts
//! that plan names and no other. No VM and no network: the policy is checked by the same rules the
//! relay decides with.

#![cfg(unix)]

use std::path::Path;

use ampoule_install::policy_for;
use ampoule_packs::core::{InstallError, Installer, Plan};
use ampoule_policy::{Context, Policy};
use ampoule_sandbox::Host;

/// A plan of each of potion's installers for this machine.
fn potion_plans() -> Vec<Plan> {
    let arch = std::env::consts::ARCH;
    let installers: [(&dyn Installer, &str); 5] = [
        (
            &ampoule_packs::apk::ApkInstaller,
            ampoule_packs::apk::VERSION,
        ),
        (&ampoule_packs::rust::RustInstaller, "1.100.1"),
        (&ampoule_packs::node::NodeInstaller, "26.14.0"),
        (&ampoule_packs::go::GoInstaller, "1.27.4"),
        (&ampoule_packs::python::PythonInstaller, "3.13.18"),
    ];
    installers
        .iter()
        .map(|(installer, version)| installer.plan(version, arch).expect("a plan"))
        .collect()
}

fn policy(plan: &Plan) -> Policy {
    let file = policy_for(plan).expect("the plan's policy");
    assert!(file.grants.is_empty(), "{plan:?}");
    assert!(file.network.bindings().is_empty(), "{plan:?}");
    assert!(file.sockets.is_empty(), "{plan:?}");
    assert!(file.ports.is_empty(), "{plan:?}");
    assert!(file.toolchains.is_empty(), "{plan:?}");
    Policy::from_file(
        file,
        &Context {
            home: Path::new("/nonexistent-home"),
            secret: &|_| Ok(None),
        },
    )
    .expect("the sandbox's rules accept it")
}

fn allowed(policy: &Policy, host: &str) -> bool {
    policy
        .rules
        .allowing(&Host::new(host).expect("a host"))
        .is_some()
}

#[test]
fn each_potion_plan_reaches_its_own_hosts_and_no_other() {
    let plans = potion_plans();
    let named: Vec<&str> = plans
        .iter()
        .flat_map(|plan| plan.hosts.iter().map(String::as_str))
        .collect();
    assert_eq!(
        named,
        [
            "packages.wolfi.dev",
            "static.rust-lang.org",
            "nodejs.org",
            "dl.google.com",
            "github.com",
            "release-assets.githubusercontent.com",
        ],
        "the hosts potion's plans name"
    );
    for plan in &plans {
        let policy = policy(plan);
        for host in &plan.hosts {
            assert!(allowed(&policy, host), "{host} is refused to {plan:?}");
            let under = format!("mirror.{host}");
            assert!(!allowed(&policy, &under), "{under} is allowed to {plan:?}");
        }
        for host in named.iter().filter(|h| !plan.hosts.iter().any(|p| p == *h)) {
            assert!(!allowed(&policy, host), "{host} is allowed to {plan:?}");
        }
        assert!(!allowed(&policy, "example.com"), "{plan:?}");
    }
}

#[test]
fn a_plan_that_names_a_pattern_or_no_host_name_is_unavailable() {
    let mut plan = potion_plans().remove(0);
    for bad in ["*.wolfi.dev", "*", "not a host", ""] {
        plan.hosts = vec![bad.to_string()];
        assert!(
            matches!(policy_for(&plan), Err(InstallError::Unavailable { .. })),
            "{bad:?} was taken as a host"
        );
    }
}

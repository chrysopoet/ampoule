//! Disposable, offline test of the isolation lost by sharing one installer session.
#[cfg(not(unix))]
fn main() {
    panic!("needs a Unix VM host");
}

#[cfg(unix)]
fn main() {
    use poet_sandbox::{GuestCommand, GuestExit};
    use poet_sandbox_packs::core::{Kind, Plan, Store};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let mode = std::env::args().nth(1).expect("pair mode");
    let shared = match mode.as_str() {
        "shared" | "negative" => true,
        "separate" => false,
        _ => panic!("unknown mode"),
    };
    let home = std::path::PathBuf::from(std::env::var_os("PAIR_HOME").expect("PAIR_HOME"));
    assert!(home
        .join(".chrysopoet/poet-sandbox/toolchains/root.lock")
        .is_file());
    let run = tempfile::tempdir().expect("trial folder");
    let locations = poet_sandbox_data::Locations::at(home, run.path().into());
    let secrets = poet_sandbox_vm::Secrets::new(
        locations,
        Arc::new(poet_sandbox_testkit::FakeSecretStore::default()),
    );
    let vm = poet_sandbox_vm::Vm::new(
        secrets,
        std::env::var("PAIR_RUNNER").expect("PAIR_RUNNER"),
        Arc::default(),
    )
    .with_install_root();
    let store = poet_sandbox_packs::store::FolderStore::new(run.path().join("store"));
    let first = "set -e; mkdir a; head -c 8388608 /dev/zero > a/data; printf first > a/id";
    let second = "set -e; if test -f a/id; then cat a/id; fi; mkdir b; head -c 8388608 /dev/zero > b/data; printf second > b/id";
    let policy = || {
        poet_sandbox_install::policy_for(&Plan {
            kind: Kind::Node,
            version: "fixture".into(),
            arch: std::env::consts::ARCH.into(),
            program: vec![],
            hosts: vec![],
        })
        .expect("empty host list")
    };
    let mut start = Duration::ZERO;
    let mut exec = Duration::ZERO;
    let mut apply = Duration::ZERO;
    let mut image = Duration::ZERO;
    let mut outputs = Vec::new();
    let mut observed = Vec::new();
    let groups: &[&[&str]] = if shared {
        &[&[first, second]]
    } else {
        &[&[first], &[second]]
    };
    for commands in groups {
        let work = tempfile::tempdir_in(run.path()).expect("workspace folder");
        let layer = tempfile::tempdir_in(run.path()).expect("layer folder");
        vm.locations()
            .locate_or_create_workspace(work.path())
            .expect("register workspace");
        let now = Instant::now();
        let mut prepared = vm
            .prepare(
                work.path(),
                policy(),
                &poet_sandbox_policy::Source::Default,
                &|_| {},
            )
            .expect("prepare installer");
        prepared.place_layer_in(layer.path());
        let mut session = vm.open(prepared).expect("open installer");
        start += now.elapsed();
        for script in *commands {
            let now = Instant::now();
            let reply = session
                .session()
                .exec(GuestCommand::new(["sh", "-c", *script]))
                .expect("run plan");
            exec += now.elapsed();
            assert!(matches!(reply.exit, GuestExit::Code(0)), "{reply:?}");
            assert!(reply.stderr.is_empty() && !reply.truncated);
            observed.extend(reply.stdout);
        }
        let now = Instant::now();
        let mut finished = session.finish().expect("finish session");
        assert!(finished.receipt.decisions.is_empty());
        finished.apply().expect("apply output");
        apply += now.elapsed();
        outputs.push(work);
    }
    assert_eq!(
        observed == b"first",
        mode == "shared",
        "unexpected cross-plan read"
    );
    if !shared {
        assert!(observed.is_empty());
    }
    let mut packs = Vec::new();
    for (folder, name, id) in [
        (&outputs[0], "a", "first"),
        (outputs.last().expect("two plans"), "b", "second"),
    ] {
        let path = folder.path().join(name);
        assert_eq!(
            std::fs::read_to_string(path.join("id")).expect("read marker"),
            id
        );
        assert_eq!(
            std::fs::read(path.join("data")).expect("read payload"),
            vec![0u8; 8388608]
        );
        let now = Instant::now();
        let digest = store.keep(&path).expect("keep pack");
        image += now.elapsed();
        store.verified_image(&digest).expect("check image");
        packs.push(poet_sandbox_packs::core::hex(&digest));
    }
    assert_ne!(packs[0], packs[1]);
    let total = start + exec + apply + image;
    println!(
        r#"{{"start":{},"exec":{},"apply":{},"image":{},"total":{},"seen":{},"a":"{}","b":"{}"}}"#,
        start.as_micros(),
        exec.as_micros(),
        apply.as_micros(),
        image.as_micros(),
        total.as_micros(),
        shared,
        packs[0],
        packs[1]
    );
}

//! Isolate release lookup, download, guest unpacking and pack publication.
use potion::{InstallError, InstallWorld, Kind, Plan, Store};
use std::sync::{atomic::AtomicBool, Arc};
use std::time::{Duration, Instant};

fn expected_exit(mode: &str, result: &Result<(), InstallError>) -> bool {
    if matches!(mode, "temp-stop" | "work-stop") {
        matches!(result, Err(InstallError::Failed { exit: 73, .. }))
    } else {
        result.is_ok()
    }
}

fn main() {
    let (prefix, tail) = potion_python::SCRIPT
        .split_once("\nname=\"cpython-")
        .expect("release search must precede the archive fetch");
    let mode = std::env::args().nth(1).expect("measurement step failed");
    let script = match mode.as_str() {
        "boot" => "true".to_owned(),
        "walk" => {
            format!("{prefix}\ntest \"$tag\" = 20261026\ntest -n \"$want\"\nrm -rf \"$dl\"")
        }
        "full" => potion_python::SCRIPT.to_owned(),
        "pinned" | "download" | "unpack" | "temp-stop" | "work-stop" | "temp-success" => {
            let (setup, _) = prefix.split_once("wget -q").expect("measurement step failed");
            let sha = "578d9da1983463ffb0c8c98ab0da2f18177f44069328eb0af847860c1eb05c3e";
            let fixed = format!("{setup}tag=20261026\nwant={sha}\nname=\"cpython-{tail}");
            if matches!(mode.as_str(), "temp-stop" | "work-stop" | "temp-success") {
                let cd = if mode.starts_with("temp-") {
                    "cd /tmp || exit 1\n"
                } else {
                    ""
                };
                let code = if mode == "temp-success" { 0 } else { 73 };
                format!("{cd}{fixed}\ntest -x python/bin/python3 || exit 1\nexit {code}\n")
            } else if mode == "pinned" {
                fixed
            } else {
                let end = if mode == "download" {
                    "\ntar --no-same-owner"
                } else {
                    "\nmv \"$dl/unpack/python\""
                };
                let (stage, _) = fixed.split_once(end).expect("measurement step failed");
                assert!(stage.contains("sha256sum"));
                format!("cd /tmp\n{stage}")
            }
        }
        _ => panic!("unknown release walk mode {mode}"),
    };
    let offline = std::env::args().nth(2).as_deref() == Some("offline");
    let (script, hosts) = if offline {
        assert!(matches!(
            mode.as_str(),
            "temp-stop" | "work-stop" | "pinned" | "temp-success"
        ));
        let fetch = r#"wget -q -O "$dl/$name" "$repo/releases/download/$tag/$name""#;
        let copy = r#"cp "$fixture" "$dl/$name""#;
        assert!(script.contains(fetch));
        let local = script.replace(fetch, copy);
        assert!(!local.contains("wget"));
        (format!("fixture=$PWD/fixture.tar.gz\n{local}"), Vec::new())
    } else {
        (script, potion_python::HOSTS.map(String::from).into())
    };
    let plan = Plan {
        kind: Kind::Python,
        version: "3.13.18".into(),
        arch: "aarch64".into(),
        program: ["sh", "-c", &script, "potion-python", "3.13.18"]
            .map(String::from)
            .into(),
        hosts,
    };
    let home = std::path::PathBuf::from(std::env::var_os("PY_TEST_HOME").expect("measurement step failed"));
    let locations = ampoule_data::Locations::at(home.clone(), home);
    let vm = ampoule_vm::Vm::new(
        ampoule_vm::Secrets::new(
            locations,
            Arc::new(ampoule_testkit::FakeSecretStore::default()),
        ),
        std::env::var("PY_RUNNER").expect("measurement step failed"),
        Arc::new(AtomicBool::new(false)),
    );
    let world = ampoule_install::VmInstallWorld::new(vm, Duration::from_secs(90));
    let volume = std::env::var("PY_TRIALS").expect("measurement step failed");
    let dir = tempfile::tempdir_in(&volume).expect("measurement step failed");
    let cache = tempfile::tempdir_in(&volume).expect("measurement step failed");
    let store = potion_store::FolderStore::new(cache.path());
    store.check_folder(dir.path()).expect("measurement step failed");
    let fixture = dir.path().join("fixture.tar.gz");
    if offline {
        std::fs::copy(std::env::var_os("PY_ARCHIVE").expect("measurement step failed"), &fixture).expect("measurement step failed");
    }
    let start = Instant::now();
    let result = world.install(&plan, dir.path());
    assert!(expected_exit(&mode, &result), "{mode}: {result:?}");
    let guest = start.elapsed().as_secs_f64() * 1000.0;
    if offline {
        std::fs::remove_file(fixture).expect("measurement step failed");
    }
    if matches!(mode.as_str(), "full" | "pinned") {
        let actual = store.keep(dir.path()).expect("measurement step failed");
        assert_eq!(
            potion::hex(&actual),
            "9cfb37c84395c922c60c5125baa353a0f8d53ba6c63315bc1a81e165e399bc03"
        );
    } else {
        assert!(dir.path().read_dir().expect("measurement step failed").next().is_none());
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(r#"{{"lookup":{ms},"world":{guest},"passed":true}}"#);
}

#[test]
fn only_the_planned_exit_counts_as_a_completed_stop() {
    for mode in ["temp-stop", "work-stop"] {
        assert!(expected_exit(mode, &Err(InstallError::failed(73, b""))));
        assert!(!expected_exit(mode, &Err(InstallError::failed(1, b""))));
        assert!(!expected_exit(mode, &Err(InstallError::TimedOut)));
        assert!(!expected_exit(mode, &Ok(())));
    }
    assert!(expected_exit("pinned", &Ok(())));
    assert!(expected_exit("temp-success", &Ok(())));
    let stop = Err(InstallError::failed(73, b""));
    assert!(!expected_exit("temp-success", &stop));
    assert!(!expected_exit(
        "pinned",
        &Err(InstallError::failed(73, b""))
    ));
}

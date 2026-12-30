use potion::{InstallWorld, Kind, Plan};
use std::sync::{atomic::AtomicBool, Arc};
use std::time::{Duration, Instant};

fn main() {
    let runner = "target/release/ampoule-belljar-runner";
    let pre = r#"set -eu
v=1.27.4; name="go$v.linux-arm64.tar.gz"; base="https://dl.google.com/go"
mkdir -p /tmp/d/unpack; cd /tmp/d
"#;
    let dl = "wget -q -O $name $base/$name\n";
    let sha = "sha256sum $name >/dev/null\n";
    let untar = "tar --no-same-owner -xzf $name -C unpack\n";
    let progs: Vec<(&str, String)> = vec![
        ("a_boot_only", "true".to_string()),
        ("b_download", format!("{pre}{dl}")),
        ("c_plus_sha", format!("{pre}{dl}{sha}")),
        (
            "d_plus_untar_in_guest_tmp",
            format!("{pre}{dl}{sha}{untar}"),
        ),
        ("e_full_script_into_work", format!("{} ", potion_go::SCRIPT)),
        (
            "f_full_script_then_fail",
            format!("{}\nexit 1\n", potion_go::SCRIPT),
        ),
    ];
    let want = std::env::args().nth(1).expect("measurement step failed");
    for (name, script) in progs.into_iter().filter(|(n, _)| *n == want) {
        let mut args = vec!["sh".to_string(), "-c".into(), script.clone()];
        if name.starts_with('e') || name.starts_with('f') {
            args.extend(["potion-go".into(), "1.27.4".into()]);
        }
        for _ in 0..1 {
            let secrets = ampoule_vm::Secrets::here().expect("measurement step failed");
            let vm = ampoule_vm::Vm::new(secrets, runner, Arc::new(AtomicBool::new(false)));
            let world = ampoule_install::VmInstallWorld::new(vm, Duration::from_secs(600));
            let into = std::path::PathBuf::from(format!(
                "/tmp/potion-cs-mnt/vmprof-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&into).expect("measurement step failed");
            let plan = Plan {
                kind: Kind::Go,
                version: "1.27.4".into(),
                arch: "aarch64".into(),
                program: args.clone(),
                hosts: vec![potion_go::HOST.to_string()],
            };
            let t = Instant::now();
            let r = world.install(&plan, &into);
            println!(
                "{{\"install_ms\": {:.1}, \"passed\": {}}}",
                t.elapsed().as_secs_f64() * 1000.0,
                r.is_ok()
            );
            let _ = std::fs::remove_dir_all(&into);
        }
    }
}

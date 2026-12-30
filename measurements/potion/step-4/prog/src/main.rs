//! One measurement of potion step 4 (potion ADR 0007): `first` installs the userland through
//! ampoule's VM install world into a new folder and keeps it in `--store`; `cached` checks the pack
//! kept under `--digest` in `--store`. Prints one run as JSON for ledgerbook. A one-off program.

use std::time::{Duration, Instant};

use ampoule_install::VmInstallWorld;
use potion::{hex, install_pack, Digest, InstallError, PackError, Store};
use potion_apk::{ApkInstaller, VERSION};
use potion_store::FolderStore;

fn parse_digest(text: &str) -> Option<Digest> {
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

fn failure(error: &PackError) -> String {
    match error {
        PackError::Install(InstallError::Refused) => "\"error\":\"refused\"".into(),
        PackError::Install(InstallError::TimedOut) => "\"error\":\"timed_out\"".into(),
        PackError::Install(InstallError::Failed { exit, .. }) => {
            format!("\"error\":\"failed\",\"exit\":{exit}")
        }
        PackError::Install(InstallError::Unavailable { .. }) => "\"error\":\"unavailable\"".into(),
        PackError::Plan(_) => "\"error\":\"plan\"".into(),
        PackError::Store(_) => "\"error\":\"store\"".into(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().cloned().unwrap_or_default();
    let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let store = FolderStore::new(flag("--store").expect("--store"));
    let started = Instant::now();
    let mut cause = String::new();
    let (digest, passed) = match mode.as_str() {
        "first" => {
            let runner = "target/release/ampoule-krun-runner";
            let secrets = ampoule_vm::Secrets::here().expect("the secret store is here");
            let vm = ampoule_vm::Vm::new(
                secrets,
                runner,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            );
            let world = VmInstallWorld::new(vm, Duration::from_secs(900));
            let scratch = std::env::temp_dir().join(format!(
                "potion-userland-{}-{}",
                std::process::id(),
                started.elapsed().as_nanos()
            ));
            std::fs::create_dir_all(&scratch).expect("scratch");
            let made = install_pack(
                &ApkInstaller,
                &world,
                &store,
                VERSION,
                std::env::consts::ARCH,
                &scratch,
            );
            if let Some(keep) = flag("--keep-folder") {
                let _ = std::fs::rename(&scratch, keep);
            }
            match made {
                Ok(pack) => (Some(pack.digest), true),
                Err(error) => {
                    eprintln!("install failed: {error:?}");
                    cause = format!(",{}", failure(&error));
                    (None, false)
                }
            }
        }
        "cached" => {
            let digest = parse_digest(&flag("--digest").expect("--digest")).expect("a digest");
            (Some(digest), store.check(&digest).is_ok())
        }
        _ => panic!("the mode is first or cached"),
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let text = digest.map(|d| hex(&d)).unwrap_or_default();
    println!("{{\"wall_ms\":{ms:.3},\"digest\":\"{text}\",\"passed\":{passed}{cause}}}");
    if !passed {
        std::process::exit(1);
    }
}

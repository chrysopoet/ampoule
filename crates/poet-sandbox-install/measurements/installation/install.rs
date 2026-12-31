//! One measurement of potion's install world: `first` installs rust 1.100.1 into a new
//! folder and keeps it in a new store; `cached` checks a pack already kept under `--digest` in
//! `--store`. Prints one run as JSON, for ledgerbook. A measurement program, not a product command.

#[cfg(unix)]
fn main() {
    measure::main()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("install: needs the VM sandbox, which is unix only");
    std::process::exit(2);
}

#[cfg(unix)]
mod measure {
    use std::time::{Duration, Instant};

    use poet_sandbox_install::VmInstallWorld;
    use poet_sandbox_packs::core::{hex, install_pack, Digest, InstallError, PackError, Store};
    use poet_sandbox_packs::rust::RustInstaller;
    use poet_sandbox_packs::store::FolderStore;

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

    /// The JSON fields of a failure: `error` is the constant identity of the failure, and `exit`
    /// the program's exit code when it ran and failed. The detail of an unavailable world goes to
    /// standard error only, so the output holds no free text.
    fn failure_fields(error: &PackError) -> String {
        match error {
            PackError::Install(InstallError::Refused) => "\"error\":\"refused\"".into(),
            PackError::Install(InstallError::TimedOut) => "\"error\":\"timed_out\"".into(),
            PackError::Install(InstallError::Failed { exit, .. }) => {
                format!("\"error\":\"failed\",\"exit\":{exit}")
            }
            PackError::Install(InstallError::Unavailable { .. }) => {
                "\"error\":\"unavailable\"".into()
            }
            PackError::Plan(_) => "\"error\":\"plan\"".into(),
            PackError::Store(_) => "\"error\":\"store\"".into(),
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mode = args.first().cloned().unwrap_or_default();
        let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
        // The runner is the one `cargo build --release -p poet-sandbox-engine` makes beside the
        // command, signed with its entitlement.
        let runner = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/release/poet-sandbox-vm-runner"
        );
        let secrets = poet_sandbox_vm::Secrets::here().expect("the secret store is here");
        let vm = poet_sandbox_vm::Vm::new(
            secrets,
            runner,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        let world = VmInstallWorld::new(vm, Duration::from_secs(900));
        let started = Instant::now();
        // The cause of a failed run, as a constant identity (potion ADR 0004), not its text.
        let mut failure: Option<String> = None;
        let (digest, passed) = match mode.as_str() {
            "first" => {
                let base = std::env::temp_dir();
                let stamp = std::process::id();
                let scratch = base.join(format!(
                    "potion-install-{stamp}-{}",
                    started.elapsed().as_nanos()
                ));
                let store_dir = match flag("--store") {
                    Some(dir) => std::path::PathBuf::from(dir),
                    None => base.join(format!(
                        "potion-store-{stamp}-{}",
                        started.elapsed().as_nanos()
                    )),
                };
                std::fs::create_dir_all(&scratch).expect("scratch");
                let store = FolderStore::new(&store_dir);
                match install_pack(
                    &RustInstaller,
                    &world,
                    &store,
                    "1.100.1",
                    std::env::consts::ARCH,
                    &scratch,
                ) {
                    Ok(pack) => (Some(pack.digest), true),
                    Err(error) => {
                        eprintln!("install failed: {error:?}");
                        failure.replace(failure_fields(&error));
                        (None, false)
                    }
                }
            }
            "cached" => {
                let store = FolderStore::new(flag("--store").expect("--store"));
                let digest =
                    parse_digest(&flag("--digest").expect("--digest")).expect("a 64-digit digest");
                let ok = store.check(&digest).is_ok();
                (Some(digest), ok)
            }
            _ => panic!("the mode is first or cached"),
        };
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let digest_text = digest.map(|d| hex(&d)).unwrap_or_default();
        let cause = failure.map(|f| format!(",{f}")).unwrap_or_default();
        println!("{{\"wall_ms\":{ms:.3},\"digest\":\"{digest_text}\",\"passed\":{passed}{cause}}}");
        if !passed {
            std::process::exit(1);
        }
    }
}

//! One measurement of potion ADR n5rb: `first` installs a pack through potion's own `install_pack`,
//! in a one-off install world that runs the plan in a Docker container of Wolfi's base image with
//! `wget`, into a new folder under `--scratch`, and keeps it in `--store`. The pack is the userland
//! (potion-apk, with gcc) unless `--kind rust --version X.Y.Z` names the Rust toolchain
//! (potion-rust) `--kind node --version X.Y.Z` Node (potion-node, ADR c3wr) , `--kind python --version X.Y.Z` Python (potion-python, ADR w5p3) or `--kind go --version X.Y.Z` Go (potion-go, ADR 7f78); `--arch x86_64` runs the plan for x86_64 in an amd64 container, emulated on
//! Apple silicon (aarch64 by default); `cached` checks the pack kept under `--digest`; `keep` keeps a folder made elsewhere
//! (the Rust pack) and prints its digest. Prints one run as JSON for ledgerbook. A one-off program:
//! the product's install world is ampoule's VM, which cannot hold names that differ only in case on
//! macOS (potion ADR 0009). This world's network is Docker's, not limited to the plan's host; apk's
//! SHA-256 pins, and each installer's checksum, still decide what is installed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use potion::{
    hex, install_pack, Digest, InstallError, InstallWorld, Installer, PackError, Plan, Store,
};
use potion_apk::{ApkInstaller, VERSION};
use potion_go::GoInstaller;
use potion_node::NodeInstaller;
use potion_python::PythonInstaller;
use potion_rust::RustInstaller;
use potion_store::FolderStore;

/// Wolfi's base image of 2026-12-11 (sha256:3a97cc2c...) with `wget`, which the plan's script
/// fetches with and the base image lacks; setup.sh builds it, for each architecture.
const IMAGE: &str = "potion-docker-world:2026-12-11";

struct DockerWorld;

impl InstallWorld for DockerWorld {
    fn install(&self, plan: &Plan, into: &Path) -> Result<(), InstallError> {
        let (platform, image) = match plan.arch.as_str() {
            "x86_64" => ("linux/amd64", format!("{IMAGE}-amd64")),
            _ => ("linux/arm64", IMAGE.to_string()),
        };
        let output = Command::new("docker")
            .args(["run", "--rm", "--platform", platform, "-w", "/work", "-v"])
            .arg(format!("{}:/work", into.display()))
            .arg(image)
            .args(&plan.program)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| InstallError::Unavailable {
                detail: e.to_string(),
            })?;
        // The plan's progress goes to standard error too, so a person sees it as before.
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        match output.status.code() {
            Some(0) => Ok(()),
            Some(exit) => Err(InstallError::failed(exit, &output.stderr)),
            None => Err(InstallError::failed(128, &output.stderr)),
        }
    }
}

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().cloned().unwrap_or_default();
    let flag = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
    let store = FolderStore::new(flag("--store").expect("--store"));
    let started = Instant::now();
    // The failure's identity, from its variant, and the program's exit code when it ran and failed
    // (wget exits 4 on a network failure): a batch shows a transient cause by these, not by text.
    let mut failure = "";
    let mut exit_code = 0;
    let (digest, passed) = match mode.as_str() {
        "first" => {
            let base = PathBuf::from(flag("--scratch").expect("--scratch"));
            let scratch = base.join(format!(
                "pack-{}-{}",
                std::process::id(),
                started.elapsed().as_nanos()
            ));
            std::fs::create_dir_all(&scratch).expect("scratch");
            let arch = flag("--arch").unwrap_or_else(|| "aarch64".to_string());
            let installer: &dyn Installer = match flag("--kind").as_deref() {
                None | Some("userland") => &ApkInstaller,
                Some("rust") => &RustInstaller,
                Some("node") => &NodeInstaller,
                Some("python") => &PythonInstaller,
                Some("go") => &GoInstaller,
                Some(other) => {
                    panic!("the kind is userland, rust, node, python or go, not {other}")
                }
            };
            let version = flag("--version").unwrap_or_else(|| VERSION.to_string());
            let made = install_pack(installer, &DockerWorld, &store, &version, &arch, &scratch);
            if let Some(keep) = flag("--keep-folder") {
                if !Path::new(&keep).exists() {
                    std::fs::rename(&scratch, &keep).expect("keeps the folder");
                }
            }
            let _ = std::fs::remove_dir_all(&scratch);
            match made {
                Ok(pack) => (Some(pack.digest), true),
                Err(error) => {
                    eprintln!("install failed: {error:?}");
                    failure = match &error {
                        PackError::Plan(_) => "plan",
                        PackError::Install(InstallError::Refused) => "refused",
                        PackError::Install(InstallError::TimedOut) => "timed_out",
                        PackError::Install(InstallError::Failed { exit, .. }) => {
                            exit_code = *exit;
                            "failed"
                        }
                        PackError::Install(InstallError::Unavailable { .. }) => "unavailable",
                        PackError::Store(_) => "store",
                    };
                    (None, false)
                }
            }
        }
        "cached" => {
            let digest = parse_digest(&flag("--digest").expect("--digest")).expect("a digest");
            (Some(digest), store.check(&digest).is_ok())
        }
        "keep" => {
            let folder = flag("--folder").expect("--folder");
            match store.keep(Path::new(&folder)) {
                Ok(d) => (Some(d), true),
                Err(e) => {
                    eprintln!("keep failed: {e:?}");
                    (None, false)
                }
            }
        }
        _ => panic!("the mode is first, cached or keep"),
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let text = digest.map(|d| hex(&d)).unwrap_or_default();
    println!(
        "{{\"wall_ms\":{ms:.3},\"digest\":\"{text}\",\"passed\":{passed},\"failure\":\"{failure}\",\"exit\":\"{exit_code}\"}}"
    );
    if !passed {
        std::process::exit(1);
    }
}

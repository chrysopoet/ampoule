//! A measurement program, for ledgerbook: one of potion's packs made ready for a guest, the first
//! time and when potion's store keeps it. It measured potion's packs against the toolchain catalog
//! ampoule had before (ledgerbook measurement `ampoule-catalog-vs-potion`, ADR cz6e).
//!
//! ```text
//! packs potion --kind rust --version 1.100.1 --mode first|cached --store DIR --volume DIR
//! ```
//!
//! The pack is built through ampoule's install world, kept by its digest in potion's store, its tree
//! written back with `Store::write_tree` into a folder on the case-sensitive volume `--volume`, and
//! that tree written as a read-only disk (a carboy image and its sidecar); when kept, the store's
//! check, the tree and the disk. `first` uses a store of its own, removed after; `cached` uses
//! `--store`, filled by the first run. Prints one JSON object: `wall_ms`, `fetch_ms` (the install and the keep), `tree_ms`,
//! `image_ms`, `store_bytes`, `image_bytes` (the image and its sidecar), `digest` and `passed`.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("packs: the install world runs on macOS only");
    std::process::exit(2);
}

#[cfg(target_os = "macos")]
fn main() {
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    use poet_sandbox::DiskWriter;
    use poet_sandbox_install::VmInstallWorld;
    use poet_sandbox_packs::core::{hex, install_pack, Installer, Store};
    use poet_sandbox_packs::store::FolderStore;

    struct Out {
        wall_ms: f64,
        fetch_ms: f64,
        tree_ms: f64,
        image_ms: f64,
        store_bytes: u64,
        image_bytes: u64,
        digest: String,
    }

    fn ms(since: Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1000.0
    }

    fn flag(args: &[String], name: &str) -> Option<String> {
        args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
    }

    fn scratch(base: &Path, what: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        base.join(format!("{what}-{}-{nanos}", std::process::id()))
    }

    fn remove(path: &Path) {
        // A pack's folders may be read-only; open them up before removing.
        let _ = std::process::Command::new("chmod")
            .args(["-R", "u+w"])
            .arg(path)
            .status();
        let _ = std::fs::remove_dir_all(path);
        let _ = std::fs::remove_file(path);
    }

    fn installer(kind: &str) -> Result<Box<dyn Installer>, String> {
        Ok(match kind {
            "rust" => Box::new(poet_sandbox_packs::rust::RustInstaller),
            "node" => Box::new(poet_sandbox_packs::node::NodeInstaller),
            "go" => Box::new(poet_sandbox_packs::go::GoInstaller),
            "python" => Box::new(poet_sandbox_packs::python::PythonInstaller),
            "userland" => Box::new(poet_sandbox_packs::apk::ApkInstaller),
            other => return Err(format!("no installer of {other}")),
        })
    }

    fn world() -> VmInstallWorld {
        let runner = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/release/poet-sandbox-vm-runner"
        );
        let secrets = poet_sandbox_vm::Secrets::here().expect("the secret store is here");
        let vm =
            poet_sandbox_vm::Vm::new(secrets, runner, std::sync::Arc::new(AtomicBool::new(false)));
        VmInstallWorld::new(vm, Duration::from_secs(1800))
    }

    fn potion(kind: &str, version: &str, store_dir: &Path, volume: &Path) -> Result<Out, String> {
        let installer = installer(kind)?;
        let store = FolderStore::new(store_dir);
        let arch = std::env::consts::ARCH;
        let started = Instant::now();
        // The digest of a kept pack is the name of its one image in the store.
        let kept = std::fs::read_dir(store_dir).ok().and_then(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .find_map(|name| name.strip_suffix(".img").map(str::to_string))
        });
        let digest = match kept {
            Some(text) => {
                let mut digest = [0u8; 32];
                for (i, byte) in digest.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16)
                        .map_err(|e| e.to_string())?;
                }
                store.check(&digest).map_err(|e| format!("{e:?}"))?;
                digest
            }
            None => {
                let into = scratch(volume, "install");
                std::fs::create_dir_all(&into).map_err(|e| e.to_string())?;
                let made = install_pack(&*installer, &world(), &store, version, arch, &into);
                remove(&into);
                made.map_err(|e| format!("{e:?}"))?.digest
            }
        };
        let fetch_ms = ms(started);
        let tree = scratch(volume, "tree");
        let at = Instant::now();
        let written = store.write_tree(&digest, &tree);
        let tree_ms = ms(at);
        written.map_err(|e| format!("{e:?}"))?;
        let image_path = scratch(volume, "image").with_extension("img");
        let at = Instant::now();
        let never = AtomicBool::new(false);
        let image = poet_sandbox_image::CarboyWriter.write(&tree, &image_path, &never);
        let image_ms = ms(at);
        let wall_ms = ms(started);
        remove(&tree);
        remove(&image_path);
        remove(&poet_sandbox::sidecar_path(&image_path));
        let image = image.map_err(|e| e.to_string())?;
        let store_bytes = std::fs::metadata(store.image_path(&digest)).map_or(0, |m| m.len());
        Ok(Out {
            wall_ms,
            fetch_ms,
            tree_ms,
            image_ms,
            store_bytes,
            image_bytes: image.bytes + image.sidecar_bytes,
            digest: hex(&digest),
        })
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let side = args.first().cloned().unwrap_or_default();
        let version = flag(&args, "--version").expect("--version");
        let mode = flag(&args, "--mode").expect("--mode first or cached");
        let given = PathBuf::from(flag(&args, "--store").expect("--store"));
        let store_dir = match mode.as_str() {
            "first" => scratch(&std::env::temp_dir(), "packs-store"),
            "cached" => given,
            _ => panic!("--mode is first or cached"),
        };
        let out = match side.as_str() {
            "potion" => potion(
                &flag(&args, "--kind").expect("--kind"),
                &version,
                &store_dir,
                Path::new(&flag(&args, "--volume").expect("--volume")),
            ),
            _ => panic!("the side is potion"),
        };
        if mode == "first" {
            remove(&store_dir);
        }
        match out {
            Ok(o) => println!(
                "{{\"wall_ms\":{:.3},\"fetch_ms\":{:.3},\"tree_ms\":{:.3},\"image_ms\":{:.3},\"store_bytes\":{},\"image_bytes\":{},\"digest\":\"{}\",\"passed\":true}}",
                o.wall_ms, o.fetch_ms, o.tree_ms, o.image_ms, o.store_bytes, o.image_bytes, o.digest
            ),
            Err(error) => {
                eprintln!("packs: {error}");
                println!("{{\"passed\":false}}");
                std::process::exit(1);
            }
        }
    }
}

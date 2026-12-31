//! One cold install in a disposable home. Ledgerbook controls repetitions.
#[cfg(not(unix))]
fn main() {
    panic!("needs a Unix VM host");
}

#[cfg(unix)]
fn main() {
    use poet_sandbox_install::VmInstallWorld;
    use poet_sandbox_packs::apk::bootstrap::{root_packages, Fetch, FetchFailed};
    use poet_sandbox_packs::core::{InstallError, InstallWorld, Plan};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Files {
        names: BTreeSet<String>,
        bytes: usize,
    }
    struct Cache(PathBuf, Arc<Mutex<Files>>);
    impl Fetch for Cache {
        fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchFailed> {
            let name = url.rsplit('/').next().expect("a split has one part");
            assert!(name.ends_with(".apk"));
            let bytes = std::fs::read(self.0.join(name)).expect("pinned archive in cache");
            let mut files = self.1.lock().expect("fetch lock");
            assert!(files.names.insert(name.to_owned()), "duplicate {name}");
            files.bytes += bytes.len();
            Ok(bytes)
        }
    }

    struct Offline(VmInstallWorld);
    impl InstallWorld for Offline {
        fn install(&self, plan: &Plan, into: &Path) -> Result<(), InstallError> {
            let mut restricted = plan.clone();
            restricted.hosts.clear();
            self.0.install(&restricted, into)
        }
    }

    let dir = tempfile::tempdir().expect("install scratch");
    let home = dir.path();
    let user = tempfile::tempdir().expect("disposable home");
    let locations =
        poet_sandbox_data::Locations::at(user.path().to_owned(), user.path().to_owned());
    let secrets = poet_sandbox_vm::Secrets::new(
        locations,
        Arc::new(poet_sandbox_testkit::FakeSecretStore::default()),
    );
    let files = Arc::new(Mutex::new(Files::default()));
    let cache = PathBuf::from(std::env::var_os("APK_CACHE").expect("APK_CACHE"));
    let runner = PathBuf::from(std::env::var_os("APK_RUNNER").expect("APK_RUNNER"));
    let vm = poet_sandbox_vm::Vm::new(secrets, runner, Arc::default())
        .with_bootstrap_fetch(Box::new(Cache(cache, files.clone())));
    let world = Offline(VmInstallWorld::new(vm, std::time::Duration::from_secs(180)));
    // Keep the output store outside the tree being packed.
    let store = poet_sandbox_packs::store::FolderStore::new(user.path().join("store"));
    let pack = poet_sandbox_packs::core::install_pack(
        &poet_sandbox_packs::apk::ApkInstaller,
        &world,
        &store,
        poet_sandbox_packs::apk::VERSION,
        std::env::consts::ARCH,
        home,
    );
    let files = files.lock().expect("fetch lock");
    let wanted = root_packages()
        .iter()
        .map(|p| format!("{}-{}.apk", p.name, p.version))
        .collect::<BTreeSet<_>>();
    if files.names != wanted {
        eprintln!("received {} of {} files", files.names.len(), wanted.len());
        for missing in wanted.difference(&files.names).take(3) {
            eprintln!("missing {missing}");
        }
        panic!("bootstrap coverage mismatch: {:?}", pack.err());
    }
    let digest = poet_sandbox_packs::core::hex(&pack.expect("offline install").digest);
    assert_eq!(digest, std::env::var("APK_DIGEST").expect("APK_DIGEST"));
    println!(
        r#"{{"files":{},"host_bytes":{},"digest":"{digest}"}}"#,
        files.names.len(),
        files.bytes
    );
}

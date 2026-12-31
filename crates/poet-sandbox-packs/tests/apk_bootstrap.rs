//! The bootstrap root (ADR n5rb): the set's packages unpacked on the host into a carboy image, from
//! files built here as `apk` builds them: a signature, a control and a data segment, each a gzip
//! member, the first two tar streams with no end.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use poet_sandbox_packs::apk as potion_apk;
use poet_vm_image as carboy;
use potion_apk::bootstrap::{root_packages, url, write_image, BootstrapError, Fetch, FetchFailed};
use potion_apk::{Package, BOOT, COMMANDS, HELD, PACKAGES};
use sha2::{Digest, Sha256};

/// An entry of a package's data.
enum E<'a> {
    Dir(&'a str, u32),
    File(&'a str, u32, &'a [u8]),
    Link(&'a str, &'a str),
    Hard(&'a str, &'a str),
}

fn segment(entries: &[(&str, &[u8])], end: bool) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for (path, bytes) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, path, *bytes).unwrap();
    }
    let mut out = b.into_inner().unwrap();
    if !end {
        out.truncate(out.len() - 1024);
    }
    out
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

fn apk(data: &[E]) -> Vec<u8> {
    let mut b = tar::Builder::new(Vec::new());
    for e in data {
        let mut h = tar::Header::new_ustar();
        match e {
            E::Dir(p, m) => {
                h.set_entry_type(tar::EntryType::Directory);
                h.set_mode(*m);
                h.set_size(0);
                h.set_cksum();
                b.append_data(&mut h, p, &[][..]).unwrap();
            }
            E::File(p, m, bytes) => {
                h.set_mode(*m);
                h.set_size(bytes.len() as u64);
                h.set_cksum();
                b.append_data(&mut h, p, *bytes).unwrap();
            }
            E::Link(p, t) => {
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_mode(0o777);
                h.set_size(0);
                b.append_link(&mut h, p, t).unwrap();
            }
            E::Hard(p, t) => {
                h.set_entry_type(tar::EntryType::Link);
                h.set_mode(0o755);
                h.set_size(0);
                b.append_link(&mut h, p, t).unwrap();
            }
        }
    }
    let data = b.into_inner().unwrap();
    [
        gzip(&segment(
            &[(".SIGN.RSA.wolfi-signing.rsa.pub", b"sig")],
            false,
        )),
        gzip(&segment(&[(".PKGINFO", b"pkgname = x\n")], false)),
        gzip(&data),
    ]
    .concat()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Serves files by URL; a URL it does not hold fails.
struct Served(BTreeMap<String, Vec<u8>>);

impl Fetch for Served {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchFailed> {
        self.0.get(url).cloned().ok_or_else(|| FetchFailed {
            detail: "404".to_string(),
        })
    }
}

/// Packages named `p0`, `p1`... at `1-r0`, pinned to the files' real SHA-256 for both
/// architectures, and a server of them.
fn set(files: Vec<Vec<u8>>) -> (Vec<Package>, Served) {
    let mut packages = Vec::new();
    let mut served = BTreeMap::new();
    for (i, bytes) in files.into_iter().enumerate() {
        let sum = leak(
            Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        );
        let p = Package {
            name: leak(format!("p{i}")),
            version: "1-r0",
            aarch64: sum,
            x86_64: sum,
        };
        served.insert(url(&p, "aarch64"), bytes);
        packages.push(p);
    }
    (packages, Served(served))
}

fn entries(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn the_root_holds_the_packages_files_as_apk_places_them() {
    let base = apk(&[
        E::Dir("usr", 0o755),
        E::Dir("usr/bin", 0o755),
        E::Link("bin", "usr/bin"),
        E::Dir("etc", 0o755),
        E::File("etc/shadow", 0o000, b"root:*"),
    ]);
    let tools = apk(&[
        E::File("usr/bin/gawk", 0o755, b"#!gawk"),
        E::Hard("usr/bin/gawk-5", "usr/bin/gawk"),
        E::Link("usr/bin/awk", "gawk"),
        E::File("bin/sh", 0o755, b"#!dash"),
        E::File("usr/lib/libz.so.1", 0o644, b"z"),
    ]);
    let (packages, served) = set(vec![base, tools]);
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("root.img");
    let root = write_image(&packages, "aarch64", &served, &image).unwrap();
    assert_eq!(entries(dir.path()), ["root.img"], "the work file is gone");

    let bytes = std::fs::read(&image).unwrap();
    let img = carboy::Image::open(&bytes).unwrap();
    assert_eq!(img.digest(), root.digest);
    let find = |p: &str| img.find(p.as_bytes()).unwrap();
    let content = |p: &str| img.content(&find(p).expect(p)).unwrap().to_vec();
    assert_eq!(content("usr/bin/gawk"), b"#!gawk");
    assert_eq!(
        content("usr/bin/gawk-5"),
        b"#!gawk",
        "a hard link is a file"
    );
    assert_eq!(
        content("usr/bin/sh"),
        b"#!dash",
        "through bin, a link to usr/bin"
    );
    assert!(find("bin/sh").is_none());
    assert_eq!(img.link_target(&find("bin").unwrap()).unwrap(), b"usr/bin");
    assert_eq!(
        img.link_target(&find("usr/bin/awk").unwrap()).unwrap(),
        b"gawk"
    );
    assert_eq!(find("usr/bin/gawk").unwrap().mode(), 0o755);
    assert_eq!(find("etc/shadow").unwrap().mode(), 0o000);
    assert_eq!(find("usr/lib").unwrap().kind(), carboy::Kind::Folder);
    assert!(find(".PKGINFO").is_none() && find(".SIGN.RSA.wolfi-signing.rsa.pub").is_none());
}

#[test]
fn the_root_holds_each_package_file_as_fetched_where_the_plan_looks() {
    let files = vec![
        apk(&[E::Dir("var", 0o755), E::File("var/lib/x", 0o600, b"x")]),
        apk(&[E::File("usr/bin/sh", 0o755, b"#!dash")]),
    ];
    let (packages, served) = set(files.clone());
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("root.img");
    write_image(&packages, "aarch64", &served, &image).unwrap();
    let bytes = std::fs::read(&image).unwrap();
    let img = carboy::Image::open(&bytes).unwrap();
    let folder = HELD.trim_start_matches('/');
    for (i, file) in files.iter().enumerate() {
        let path = format!("{folder}/p{i}-1-r0.apk");
        let entry = img.find(path.as_bytes()).unwrap().expect(&path);
        assert_eq!(img.content(&entry).unwrap(), &file[..], "{path}");
        assert_eq!(entry.mode(), 0o644, "{path}");
    }
    assert_eq!(
        img.content(&img.find(b"var/lib/x").unwrap().unwrap())
            .unwrap(),
        b"x",
        "a package's own files under var stay"
    );
}

#[test]
fn the_root_packages_are_the_set_then_each_boot_file_it_lacks_once() {
    let packages = root_packages();
    assert_eq!(packages[..PACKAGES.len()], PACKAGES[..]);
    for boot in BOOT {
        assert_eq!(
            packages.iter().filter(|p| *p == boot).count(),
            1,
            "{}",
            boot.name
        );
    }
    let mut names: Vec<&str> = packages.iter().map(|p| p.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), packages.len(), "no package twice");
}

#[test]
fn a_later_package_leaves_its_file_where_two_place_one() {
    let (packages, served) = set(vec![
        apk(&[E::File("etc/os-release", 0o644, b"first")]),
        apk(&[E::File("etc/os-release", 0o644, b"second")]),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("root.img");
    write_image(&packages, "aarch64", &served, &image).unwrap();
    let bytes = std::fs::read(&image).unwrap();
    let img = carboy::Image::open(&bytes).unwrap();
    let entry = img.find(b"etc/os-release").unwrap().unwrap();
    assert_eq!(img.content(&entry).unwrap(), b"second");
}

/// Each refusal leaves neither an image nor its work file.
fn refused(packages: &[Package], arch: &str, served: &Served) -> BootstrapError {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("root.img");
    let got = write_image(packages, arch, served, &image).unwrap_err();
    assert!(entries(dir.path()).is_empty(), "{got:?} leaves nothing");
    got
}

#[test]
fn a_file_that_differs_from_its_pin_is_refused() {
    let (mut packages, served) = set(vec![apk(&[E::File("a", 0o644, b"a")])]);
    packages[0].aarch64 = "00";
    let got = refused(&packages, "aarch64", &served);
    assert_eq!(got.code(), "bootstrap_mismatch");
    assert!(
        matches!(got, BootstrapError::Mismatch { url } if url.ends_with("/aarch64/p0-1-r0.apk"))
    );
}

#[test]
fn a_fetch_that_fails_is_refused_with_its_url() {
    let (packages, _) = set(vec![apk(&[E::File("a", 0o644, b"a")])]);
    let got = refused(&packages, "aarch64", &Served(BTreeMap::new()));
    assert_eq!(
        got,
        BootstrapError::Fetch {
            url: "https://packages.wolfi.dev/os/aarch64/p0-1-r0.apk".to_string(),
            detail: "404".to_string()
        }
    );
}

#[test]
fn bytes_that_are_no_package_are_malformed() {
    let (packages, served) = set(vec![b"not a package".to_vec()]);
    assert_eq!(
        refused(&packages, "aarch64", &served).code(),
        "bootstrap_malformed"
    );
}

#[test]
fn a_file_where_another_package_has_a_folder_is_malformed() {
    let (packages, served) = set(vec![
        apk(&[E::Dir("usr/lib", 0o755)]),
        apk(&[E::File("usr/lib", 0o644, b"x")]),
    ]);
    assert_eq!(
        refused(&packages, "aarch64", &served).code(),
        "bootstrap_malformed"
    );
}

#[test]
fn an_architecture_the_set_is_not_pinned_for_is_refused() {
    let (packages, served) = set(vec![apk(&[E::File("a", 0o644, b"a")])]);
    assert_eq!(
        refused(&packages, "riscv64", &served),
        BootstrapError::UnsupportedArch
    );
}

/// Fetches with this machine's `curl`, for the test with the network.
struct Curl;

impl Fetch for Curl {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, FetchFailed> {
        let failed = |detail: String| FetchFailed { detail };
        let out = std::process::Command::new("curl")
            .args(["-fsSL", url])
            .output()
            .map_err(|e| failed(e.to_string()))?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(failed(String::from_utf8_lossy(&out.stderr).into_owned()))
        }
    }
}

/// The real set, from Wolfi's repository: every command a plan runs is in the root's `usr/bin`,
/// as a file or a link to one, and every file the userland's plan names is held. Needs the
/// network and `curl`; in the local 1-hour group.
#[test]
#[ignore = "fetches the whole pinned set from packages.wolfi.dev"]
fn the_real_sets_root_gives_every_command_a_plan_runs() {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("root.img");
    write_image(&root_packages(), "aarch64", &Curl, &image).unwrap();
    let bytes = std::fs::read(&image).unwrap();
    let img = carboy::Image::open(&bytes).unwrap();
    let folder = HELD.trim_start_matches('/');
    for p in BOOT.iter().chain(PACKAGES) {
        let path = format!("{folder}/{}-{}.apk", p.name, p.version);
        assert!(img.find(path.as_bytes()).unwrap().is_some(), "{path}");
    }
    for command in COMMANDS {
        let mut path = format!("usr/bin/{command}");
        for _ in 0..8 {
            let entry = img
                .find(path.as_bytes())
                .unwrap()
                .unwrap_or_else(|| panic!("{path} is in the root"));
            if entry.kind() != carboy::Kind::Symlink {
                assert_eq!(entry.kind(), carboy::Kind::File, "{path}");
                break;
            }
            let target = String::from_utf8(img.link_target(&entry).unwrap().to_vec()).unwrap();
            path = match target.strip_prefix('/') {
                Some(abs) => abs.to_string(),
                None => format!("usr/bin/{target}"),
            };
        }
    }
}

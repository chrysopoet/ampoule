//! Caller-owned policy. poet-sandbox neither selects caches nor interprets their contents.
use super::{real, session_with, Real};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

#[derive(Clone, PartialEq, Eq)]
struct Inputs {
    lock: Vec<u8>,
    target: String,
    tools: Vec<u8>,
    image: String,
}

struct Cache {
    inputs: Inputs,
    packages: String,
    build: String,
}

impl Cache {
    fn select(&self, current: &Inputs, mode: &str) -> Vec<&str> {
        if current != &self.inputs {
            return vec![];
        }
        match mode {
            "clean" => vec![],
            "packages" => vec!["--seed", &self.packages],
            "built" => vec!["--seed", &self.packages, "--seed", &self.build],
            _ => panic!("unknown mode"),
        }
    }
}

fn controls(cache: &Cache) {
    for mutate in 0..4 {
        let mut key = cache.inputs.clone();
        match mutate {
            0 => key.lock.push(1),
            1 => key.target.push('2'),
            2 => key.tools.push(1),
            _ => key.image.push('2'),
        }
        assert!(cache.select(&key, "built").is_empty());
        assert!(cache.select(&key, "packages").is_empty());
    }
    assert_eq!(cache.select(&cache.inputs, "built").len(), 4);
}

#[test]
fn every_input_is_required_for_a_seed_hit() {
    controls(&Cache {
        inputs: Inputs {
            lock: vec![1],
            target: "arm".into(),
            tools: vec![2],
            image: "base".into(),
        },
        packages: "packages=a".into(),
        build: "target=b".into(),
    });
}

const RUST: (&str, &str, &str) = (
    "rust",
    "1.100.1",
    "b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7",
);
const LINKER: (&str, &str, &str) = (
    "userland",
    "2026.12.21",
    "0bd6b0e4bf50427a964cb0019b3defb5bbc01333a80315bd2915426e2c7a2b03",
);
const NODE: (&str, &str, &str) = (
    "node",
    "26.14.0",
    "f3d603ed8cb06d46b66352b3a12ac4f76dcf4be59c11b96bb06e50223281df79",
);

fn setup(room: &Real, cargo: bool) {
    let source = PathBuf::from(std::env::var_os("POET_SANDBOX_TEST_TOOLCHAINS").unwrap());
    let mut lock = String::from("lock = 1\n");
    let mut tools = vec![];
    let packs = if cargo {
        vec![RUST, LINKER]
    } else {
        vec![NODE]
    };
    for (kind, version, digest) in packs {
        let into = room
            .home
            .join(".chrysopoet/poet-sandbox/toolchains")
            .join(digest);
        assert!(Command::new("cp")
            .args(["-c", "-R", "-p"])
            .arg(source.join(digest))
            .arg(into)
            .status()
            .unwrap()
            .success());
        tools.push(format!("{kind}@{version}"));
        lock.push_str(&format!(
            "[[pack]]\nkind = \"{kind}\"\nversion = \"{version}\"\narch = \"aarch64\"\ndigest = \"{digest}\"\n"
        ));
    }
    fs::write(room.policy.with_extension("lock"), lock).unwrap();
    let dir = &room.project;
    let hosts = if cargo {
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(
            dir.join("src/main.rs"),
            r#"fn main() { println!("{}", itoa::Buffer::new().format(42)); }"#,
        )
        .unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname=\"probe\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[dependencies]\nitoa=\"=1.0.19\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("Cargo.lock"),
            r#"version = 4
[[package]]
name = "probe"
version = "0.1.0"
dependencies = ["itoa"]
[[package]]
name = "itoa"
version = "1.0.19"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "3bd1574e617a9a6c1f8f8181bd7e841e1f20e4277607ef28945765188d6284d4"
"#,
        )
        .unwrap();
        vec!["index.crates.io", "static.crates.io"]
    } else {
        let manifest =
            json!({"name":"probe","version":"1.0.0","dependencies":{"is-number":"7.0.0"}});
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        let lock = json!({
            "name":"probe", "version":"1.0.0", "lockfileVersion":3, "requires":true,
            "packages":{"":manifest,"node_modules/is-number":{
                "version":"7.0.0",
                "resolved":"https://registry.npmjs.org/is-number/-/is-number-7.0.0.tgz",
                "integrity":"sha512-41Cifkg6e8TylSpdtTpeLVMqvSBEVzTttHvERD741+pnZ8ANv0004MRL43QKPDlK9cGvNp6NZWZUBlbGXYxxng=="
            }}
        });
        fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
        vec!["registry.npmjs.org"]
    };
    fs::write(
        &room.policy,
        format!("memory_mib = 4096\ncpus = 2\ntoolchains = {tools:?}\nhosts = {hosts:?}\n"),
    )
    .unwrap();
}

fn seed(room: &Real, kept: &str, path: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
        .args(["--json", "seed", "make", "--kept", kept, "--path", path])
        .args(["--label", path])
        .env("HOME", &room.home)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let made: Value = serde_json::from_slice(&output.stdout).unwrap();
    format!("{path}={}", made["digest"].as_str().unwrap())
}

fn script(cargo: bool, mode: &str) -> String {
    if cargo {
        let fetch = if mode == "clean" {
            "cargo fetch --locked;"
        } else {
            ""
        };
        format!(
            "export CARGO_HOME=/work/packages; {fetch} cargo build --frozen; ./target/debug/probe"
        )
    } else {
        let install = match mode {
            "built" => "",
            "packages" => "npm ci --offline --ignore-scripts --no-audit --no-fund >&2;",
            _ => "npm ci --ignore-scripts --no-audit --no-fund >&2;",
        };
        format!("export npm_config_cache=/work/packages npm_config_update_notifier=false; {install} node -e 'if(require(\"is-number\")(42))console.log(42)'")
    }
}

#[test]
#[ignore = "signed runner, pinned toolchains and public registry downloads"]
fn cache_trial() {
    let room = real();
    let mode = std::env::var("CACHE_MODE").unwrap();
    let cargo = match std::env::var("CACHE_TOOL").unwrap().as_str() {
        "cargo" => true,
        "npm" => false,
        _ => panic!("unknown tool"),
    };
    setup(&room, cargo);
    let inputs = || Inputs {
        lock: fs::read(room.project.join(if cargo {
            "Cargo.lock"
        } else {
            "package-lock.json"
        }))
        .unwrap(),
        target: "aarch64-unknown-linux-gnu".into(),
        tools: fs::read(room.policy.with_extension("lock")).unwrap(),
        image: room.root_digest(),
    };
    let original = inputs();
    let line = json!({"argv":["sh","-ec",script(cargo,"clean")],"timeout_ms":90000});
    let events = session_with(&room, &room.policy, &["--keep"], &[&line.to_string()]);
    let exit = events.iter().find(|e| e["event"] == "exited").unwrap();
    assert_eq!(exit["exit"]["code"], 0, "{events:?}");
    let kept = events.last().unwrap()["kept"].as_str().unwrap();
    let build = if cargo { "target" } else { "node_modules" };
    let cache = Cache {
        inputs: original,
        packages: seed(&room, kept, "packages"),
        build: seed(&room, kept, build),
    };
    controls(&cache);
    let extra = cache.select(&inputs(), &mode);
    assert_eq!(extra.is_empty(), mode == "clean");
    let mut cmd = room.command(&extra, &["sh", "-ec", &script(cargo, &mode)]);
    let start = Instant::now();
    let output = cmd.output().unwrap();
    let elapsed = start.elapsed().as_micros();
    assert!(output.status.success(), "{output:?}");
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["outcome"]["stdout"], "42\n");
    let receipt = &value["receipt"];
    assert_eq!(receipt["seeds"].as_array().unwrap().len(), extra.len() / 2);
    let (pairs, rest) = extra.as_chunks::<2>();
    assert!(rest.is_empty());
    for pair in pairs {
        let (path, digest) = pair[1].split_once('=').unwrap();
        assert!(receipt["seeds"]
            .as_array()
            .unwrap()
            .contains(&json!({"path":path,"digest":digest})));
    }
    let network = receipt["decisions"]["events"].as_array().unwrap().len();
    assert_eq!(network == 0, mode != "clean");
    let usage = &value["usage"];
    let peak = usage["peak_footprint_bytes"]
        .as_u64()
        .or(usage["peak_memory_bytes"].as_u64())
        .unwrap();
    assert!(peak > 0);
    assert!(!room.project.join(build).exists());
    assert!(!room.project.join("packages").exists());
    let rebuilt = if cargo {
        let log = value["outcome"]["stderr"].as_str().unwrap();
        assert!(log.contains("Finished"), "{log}");
        log.contains("Compiling itoa")
    } else {
        mode != "built"
    };
    assert!(mode == "built" || rebuilt);
    let result = json!({"us":elapsed,"network":network,"peak":peak,"rebuilt":u8::from(rebuilt)});
    println!("CACHE {result}");
}

//! Property and fuzz tests of the policy file (ADR 0010). The seed and the number of cases are fixed,
//! so every run checks the same inputs.
//!
//! The schema states every rule a policy file must meet that can be checked from the file alone. So
//! a file the schema accepts is accepted by the whole path a file takes to a run (`parse`, then
//! `Policy::from_file`, then the core's `World::validate`), and a file it refuses is refused there,
//! for every file whose other rules hold: its folders exist, its secrets have values, its secrets
//! are bound to allowed hosts, no two grants share a guest path, and no port is a `proxy_port` the
//! file sets (ADR 0033).

use std::path::{Path, PathBuf};

#[cfg(unix)]
use ampoule_policy::schema;
use ampoule_policy::{parse, Context, Policy};
use ampoule_sandbox::{Access, Grant, World};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::{json, Map, Value};

fn config() -> Config {
    Config {
        cases: 2048,
        rng_seed: RngSeed::Fixed(0x706f_6c69_6379),
        failure_persistence: None,
        ..Config::default()
    }
}

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A home with a `vendor` folder, and an absolute folder, which grants may name.
struct Place {
    _dir: tempfile::TempDir,
    home: PathBuf,
    absolute: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join("vendor")).unwrap();
    let absolute = dir.path().join("data");
    std::fs::create_dir_all(&absolute).unwrap();
    Place {
        _dir: dir,
        home,
        absolute,
    }
}

/// A value for a key: mostly one of `valid`, sometimes one of `invalid`, and rarely the key left out
/// (`None`), so most documents have at most one fault, and that fault decides.
fn pick(valid: Vec<Value>, invalid: Vec<Value>) -> impl Strategy<Value = Option<Value>> {
    prop_oneof![
        1 => Just(None),
        16 => proptest::sample::select(valid).prop_map(Some),
        3 => proptest::sample::select(invalid).prop_map(Some),
    ]
}

/// Host names the product accepts.
fn valid_host_names() -> Vec<Value> {
    vec![
        json!("crates.io"),
        json!("Example.COM"),
        json!("a-b.example"),
        json!(format!("{}.example", "a".repeat(63))),
    ]
}

/// The values a host name may be given, valid and not.
fn host_names() -> Vec<Value> {
    vec![
        json!("crates.io"),
        json!("static.crates.io"),
        json!("Example.COM"),
        json!("a-b.example"),
        json!("-bad.example"),
        json!("bad-.example"),
        json!("bad..example"),
        json!(""),
        json!("bad host"),
        json!("bad_host.example"),
        json!(format!("{}.example", "a".repeat(64))),
        json!(7),
    ]
}

/// Stands for an absolute folder that exists, until [`with_folder`] puts one in its place.
const ABSOLUTE: &str = "@absolute@";

/// The document with every [`ABSOLUTE`] replaced by `folder`.
fn with_folder(document: &Value, folder: &Path) -> Value {
    match document {
        Value::String(text) if text == ABSOLUTE => json!(folder.display().to_string()),
        Value::Array(items) => Value::Array(items.iter().map(|v| with_folder(v, folder)).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), with_folder(v, folder)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A document near the schema: each key with valid and invalid values, or left out, and sometimes a
/// key the schema does not know.
fn document() -> impl Strategy<Value = Value> {
    let digest = pick(
        vec![json!(DIGEST)],
        vec![
            json!(DIGEST.to_uppercase()),
            json!(&DIGEST[..63]),
            json!(format!("{DIGEST}0")),
            json!(5),
        ],
    );
    let memory = pick(
        vec![json!(512), json!(1), json!(4_294_967_295u64)],
        vec![json!(0), json!(-1), json!(4_294_967_296u64), json!("512")],
    );
    let cpus = pick(
        vec![json!(1), json!(255)],
        vec![json!(0), json!(256), json!(-3), json!("2")],
    );
    let hosts = prop_oneof![
        1 => Just(None),
        1 => Just(Some(json!("crates.io"))),
        8 => prop::collection::vec(
            prop_oneof![
                6 => proptest::sample::select(valid_host_names()),
                1 => proptest::sample::select(host_names()),
            ],
            0..3,
        )
        .prop_map(|names| Some(Value::Array(names))),
    ];
    let grant = (
        pick(
            vec![json!("~/vendor"), json!(ABSOLUTE)],
            vec![json!("vendor"), json!("./vendor"), json!(3)],
        ),
        pick(
            vec![
                json!("/vendor"),
                json!("/.cache"),
                json!("/a/b"),
                json!("/..x"),
            ],
            vec![
                json!("/"),
                json!("/work"),
                json!("/a/.."),
                json!("/../x"),
                json!("/./x"),
                json!("//x"),
                json!("/a/"),
                json!("vendor"),
                json!("/a b"),
                json!(9),
            ],
        ),
        pick(
            vec![json!("ro"), json!("rw")],
            vec![json!("write"), json!("RO"), json!(1)],
        ),
        prop::bool::weighted(0.05),
    )
        .prop_map(|(host, guest, access, extra)| {
            let mut grant = Map::new();
            for (key, value) in [("host", host), ("guest", guest), ("access", access)] {
                if let Some(value) = value {
                    grant.insert(key.into(), value);
                }
            }
            if extra {
                grant.insert("mode".into(), json!("x"));
            }
            Value::Object(grant)
        });
    let grants = prop_oneof![
        1 => Just(None),
        1 => Just(Some(json!("~/vendor"))),
        4 => prop::collection::vec(grant, 0..2).prop_map(|grants| Some(Value::Array(grants))),
    ];
    let secret_name = pick(
        vec![json!("TOKEN")],
        vec![json!("bad-name"), json!(""), json!(4)],
    );
    let secrets = prop_oneof![
        2 => Just(None),
        1 => Just(Some(json!([]))),
        2 => (secret_name, prop::bool::ANY, prop::bool::weighted(0.1)).prop_map(|(name, with_hosts, extra)| {
            let mut secret = Map::new();
            if let Some(name) = name {
                secret.insert("name".into(), name);
            }
            if with_hosts {
                // Bound to no host, so the binding is always inside the allowed hosts.
                secret.insert("hosts".into(), json!([]));
            }
            if extra {
                secret.insert("value".into(), json!("x"));
            }
            Some(json!([Value::Object(secret)]))
        }),
    ];
    let review = prop_oneof![
        2 => Just(None),
        2 => prop::collection::vec(
            pick(
                vec![json!("dist/"), json!(".env.example"), json!("a b/*.txt")],
                vec![json!(""), json!("   "), json!("two\nlines"), json!(7)],
            )
            .prop_map(|pattern| pattern.unwrap_or(json!("dist/"))),
            0..3,
        )
        .prop_map(|patterns| Some(Value::Array(patterns))),
        1 => Just(Some(json!("dist/"))),
    ];
    let toolchains = prop_oneof![
        4 => Just(None),
        4 => proptest::sample::select(vec![
            json!([]),
            json!(["node@26.14.0"]),
            json!(["go@1.27.4", "rust@1.100.1"]),
        ])
        .prop_map(Some),
        1 => proptest::sample::select(vec![
            json!(["Node@1"]),
            json!(["node"]),
            json!(["node@"]),
            json!([3]),
            json!("node@1"),
        ])
        .prop_map(Some),
    ];
    let ports = prop_oneof![
        4 => Just(None),
        4 => proptest::sample::select(vec![
            json!([]),
            json!(["127.0.0.1:11434"]),
            json!(["127.0.0.1:1", "127.0.0.1:65535"]),
        ])
        .prop_map(Some),
        1 => proptest::sample::select(vec![
            json!(["0.0.0.0:80"]),
            json!(["127.0.0.1:0"]),
            json!(["127.0.0.1:65536"]),
            json!(["127.0.0.1:27631"]),
            json!(["127.0.0.1:1", "127.0.0.1:1"]),
            json!([80]),
        ])
        .prop_map(Some),
    ];
    // Sockets at ports no port or proxy port above is (ADR 0047): a collision between two fields is
    // the parser's to refuse, which the schema cannot say.
    let sockets = prop_oneof![
        4 => Just(None),
        4 => proptest::sample::select(vec![
            json!([]),
            json!([{"path": "/run/db.sock", "port": 7000}]),
            json!([{"path": "~/run/a.sock", "port": 7000}, {"path": "/b.sock", "port": 7001}]),
        ])
        .prop_map(Some),
        1 => proptest::sample::select(vec![
            json!([{"path": "/a.sock", "port": 0}]),
            json!([{"path": "/a.sock", "port": 65536}]),
            json!([{"path": "run/a.sock", "port": 7000}]),
            json!([{"path": "/a.sock"}]),
            json!([{"port": 7000}]),
            json!([{"path": "/a.sock", "port": 7000, "mode": "x"}]),
            json!([{"path": 7, "port": 7000}]),
            json!(["/a.sock"]),
            json!({"path": "/a.sock", "port": 7000}),
        ])
        .prop_map(Some),
    ];
    // A proxy port none of the ports above is, so a collision comes only from the default (ADR 0033).
    // Mostly absent, so the default's rule is met often.
    let proxy_port = prop_oneof![
        8 => Just(None),
        4 => proptest::sample::select(vec![json!(3128), json!(8080), json!(1024)]).prop_map(Some),
        1 => proptest::sample::select(vec![json!(0), json!(65536), json!(-1), json!("3128")])
            .prop_map(Some),
    ];
    (
        (digest, memory, cpus, hosts),
        (grants, secrets, review, toolchains, ports, proxy_port),
        (sockets, prop::bool::weighted(0.05)),
    )
        .prop_map(
            |(
                (digest, memory, cpus, hosts),
                (grants, secrets, review, toolchains, ports, proxy_port),
                (sockets, extra),
            )| {
                let mut document = Map::new();
                for (key, value) in [
                    ("image_digest", digest),
                    ("memory_mib", memory),
                    ("cpus", cpus),
                    ("hosts", hosts),
                    ("grants", grants),
                    ("secrets", secrets),
                    ("review", review),
                    ("toolchains", toolchains),
                    ("ports", ports),
                    ("proxy_port", proxy_port),
                    ("sockets", sockets),
                ] {
                    if let Some(value) = value {
                        document.insert(key.into(), value);
                    }
                }
                if extra {
                    document.insert("extra".into(), json!(1));
                }
                Value::Object(document)
            },
        )
}

/// The document as a TOML file.
fn toml_text(document: &Value) -> String {
    let table: toml::Table = serde_json::from_value(document.clone()).expect("a TOML table");
    toml::to_string(&table).expect("TOML text")
}

/// Whether the whole path a file takes to a run accepts it.
fn product_accepts(text: &str, place: &Place) -> bool {
    let secret = |name: &str| -> Result<Option<Vec<u8>>, String> {
        Ok((name == "TOKEN").then(|| b"value".to_vec()))
    };
    let Ok(file) = parse(text) else { return false };
    let context = Context {
        home: &place.home,
        secret: &secret,
    };
    let Ok(policy) = Policy::from_file(file, &context) else {
        return false;
    };
    let mut grants = vec![Grant {
        host: place.absolute.clone(),
        guest: "/work".into(),
        access: Access::ReadWrite,
    }];
    grants.extend(policy.grants);
    World {
        image: place.absolute.clone(),
        image_digest: policy.image_digest,
        grants,
        memory_mib: policy.memory_mib,
        cpus: policy.cpus,
        relay: None,
        trust: None,
        ports: policy.ports.iter().map(|p| (*p, PathBuf::new())).collect(),
        proxy_port: policy.proxy_port,
        overlay: None,
        disks: vec![],
    }
    .validate()
    .is_ok()
}

#[cfg(unix)]
proptest! {
    #![proptest_config(config())]

    #[test]
    fn the_schema_accepts_exactly_the_files_the_product_accepts(document in document()) {
        // Without `image_digest` a file runs the image this build pins for the machine (ADR 0069),
        // which the schema cannot see: on an architecture with none, such a file is refused.
        prop_assume!(
            document.get("image_digest").is_some()
                || ampoule_policy::base_image_digest(std::env::consts::ARCH).is_some()
        );
        let place = place();
        let document = with_folder(&document, &place.absolute);
        let text = toml_text(&document);
        let validator = jsonschema::validator_for(&schema()).unwrap();
        prop_assert_eq!(
            validator.is_valid(&document),
            product_accepts(&text, &place),
            "{}", text
        );
    }

    /// The schema's pattern for a guest path and the core's rule accept the same strings.
    #[test]
    fn the_guest_path_pattern_is_the_cores_rule(path in "[/a.é_ -]{0,8}") {
        let guest = schema()["properties"]["grants"]["items"]["properties"]["guest"].clone();
        let mut pattern = guest;
        pattern.as_object_mut().unwrap().remove("not");
        let validator = jsonschema::validator_for(&pattern).unwrap();
        prop_assert_eq!(validator.is_valid(&json!(path)), ampoule_sandbox::is_guest_path(&path), "{:?}", path);
    }

    /// The schema's pattern for a host name and the core's rule accept the same strings.
    #[test]
    fn the_host_pattern_is_the_cores_rule(name in "[aZ0.-]{0,6}|[a-]{60,66}(\\.[a]{1,3})?") {
        let host = schema()["properties"]["hosts"]["items"].clone();
        let validator = jsonschema::validator_for(&host).unwrap();
        prop_assert_eq!(validator.is_valid(&json!(name)), ampoule_sandbox::Host::new(&name).is_ok(), "{:?}", name);
    }

    #[test]
    fn random_text_never_makes_the_parser_panic(text in ".{0,200}") {
        let _ = parse(&text);
    }

    #[test]
    fn a_valid_file_with_a_line_changed_never_makes_the_parser_panic(
        line in 0usize..16,
        change in prop_oneof![Just(0u8), Just(1), Just(2)],
        noise in ".{0,12}",
    ) {
        let text = format!(
            "image_digest = \"{DIGEST}\"\nmemory_mib = 512\ncpus = 2\nhosts = [\"crates.io\"]\n\n[[grants]]\nhost = \"~/vendor\"\nguest = \"/vendor\"\naccess = \"ro\"\n\n[[secrets]]\nname = \"TOKEN\"\nhosts = [\"crates.io\"]\n"
        );
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        let at = line % lines.len();
        match change {
            0 => { lines.remove(at); }
            1 => { let copy = lines[at].clone(); lines.insert(at, copy); }
            _ => { lines[at].push_str(&noise); }
        }
        let _ = parse(&lines.join("\n"));
    }

    #[test]
    fn a_valid_file_means_the_values_it_was_made_from(
        memory in 1u32..=u32::MAX,
        cpus in 1u8..=u8::MAX,
        read_only in any::<bool>(),
        host in proptest::sample::select(vec!["crates.io", "a-b.example", "x1.y2.z3"]),
    ) {
        let place = place();
        let access = if read_only { "ro" } else { "rw" };
        let text = format!(
            "image_digest = \"{DIGEST}\"\nmemory_mib = {memory}\ncpus = {cpus}\nhosts = [\"{host}\"]\n\n[[grants]]\nhost = \"~/vendor\"\nguest = \"/vendor\"\naccess = \"{access}\"\n"
        );
        let secret = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(None) };
        let context = Context { home: &place.home, secret: &secret };
        let policy = Policy::from_file(parse(&text).unwrap(), &context).unwrap();
        prop_assert_eq!(policy.image_digest, DIGEST);
        prop_assert_eq!(policy.memory_mib, memory);
        prop_assert_eq!(policy.cpus, cpus);
        prop_assert_eq!(policy.grants.len(), 1);
        prop_assert_eq!(&policy.grants[0].host, &place.home.join("vendor"));
        prop_assert_eq!(&policy.grants[0].guest, "/vendor");
        prop_assert_eq!(policy.grants[0].access, if read_only { Access::ReadOnly } else { Access::ReadWrite });
        prop_assert_eq!(policy.rules.hosts().len(), 1);
    }
}

/// The documents are near enough to the schema to test it: at least one in ten is accepted, and at
/// least one in ten refused (about one in five was accepted when this was written).
#[test]
fn the_generated_documents_are_both_accepted_and_refused_often() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let place = place();
    let mut runner = TestRunner::new(config());
    let strategy = document();
    let total = 1000;
    let accepted = (0..total)
        .filter(|_| {
            let document = with_folder(
                &strategy.new_tree(&mut runner).unwrap().current(),
                &place.absolute,
            );
            product_accepts(&toml_text(&document), &place)
        })
        .count();
    assert!(
        (100..=900).contains(&accepted),
        "{accepted} of {total} generated documents were accepted"
    );
}

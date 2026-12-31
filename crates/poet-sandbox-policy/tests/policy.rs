//! The policy file: what it reads, what it refuses, what it means, and what its schema says. That the
//! parser and the schema accept the same files is checked by the property tests (`properties.rs`).

use std::path::{Path, PathBuf};

use poet_sandbox::{Access, Error, ErrorCode, PolicyProblem};
use poet_sandbox_policy::{parse, schema, Context, Policy, SecretSource};

const DIGEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn full() -> String {
    String::from(
        r#"
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io"]

[[grants]]
host = "~/vendor"
guest = "/vendor"
access = "ro"

[[grants]]
host = "/data/cache"
guest = "/cache"
access = "rw"

[[secrets]]
name = "CRATES_TOKEN"
hosts = ["crates.io"]
"#,
    )
}

/// A context whose only secret is `CRATES_TOKEN`, with the value `value`.
fn context<'a>(home: &'a Path, secret: SecretSource<'a>) -> Context<'a> {
    Context { home, secret }
}

fn value(name: &str) -> Result<Option<Vec<u8>>, String> {
    match name {
        "CRATES_TOKEN" => Ok(Some(b"token-value".to_vec())),
        _ => Ok(None),
    }
}

fn policy(text: &str, secret: SecretSource<'_>) -> Result<Policy, Error> {
    let file = parse(text)?;
    Policy::from_file(file, &context(Path::new("/home/u"), secret))
}

#[test]
fn a_full_policy_is_read_and_means_what_it_says() {
    let policy = policy(&full(), &value).unwrap();
    assert_eq!((policy.memory_mib, policy.cpus), (512, 2));
    assert_eq!(policy.grants[0].host, Path::new("/home/u/vendor"));
    assert_eq!(policy.grants[0].access, Access::ReadOnly);
    assert_eq!(policy.grants[1].access, Access::ReadWrite);
    assert_eq!(policy.rules.hosts().len(), 2);
    assert_eq!(policy.rules.bindings()[0].name, "CRATES_TOKEN");
}

#[test]
fn an_empty_policy_grants_nothing() {
    let text = String::from("memory_mib = 256\ncpus = 1\n");
    let policy = policy(&text, &value).unwrap();
    assert!(policy.grants.is_empty());
    assert!(policy.rules.hosts().is_empty());
}

#[test]
fn a_key_that_is_not_in_the_schema_is_refused() {
    let text = format!("{}\nsurprise = true\n", full());
    match parse(&text) {
        Err(Error::PolicyInvalid(PolicyProblem::Syntax(message))) => {
            assert!(message.contains("surprise"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_required_key_that_is_missing_is_refused() {
    for missing in ["memory_mib", "cpus"] {
        let text: String = full()
            .lines()
            .filter(|line| !line.starts_with(missing))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(parse(&text).is_err(), "{missing} may be missing");
    }
}

#[test]
fn the_wrong_kind_of_value_is_refused() {
    let text = full().replace("memory_mib = 512", "memory_mib = \"lots\"");
    assert!(parse(&text).is_err());
    let text = full().replace("access = \"ro\"", "access = \"read\"");
    assert!(parse(&text).is_err());
}

#[test]
fn a_relative_grant_folder_is_refused() {
    let text = full().replace("host = \"~/vendor\"", "host = \"vendor\"");
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::BadGrantPath(_)))
    ));
}

#[test]
fn skip_patterns_are_read_and_an_empty_or_split_one_is_refused() {
    let read = policy(
        &format!("skip = [\"repos/\", \"*.bak\"]\n{}", full()),
        &value,
    )
    .unwrap();
    assert_eq!(read.skip, ["repos/", "*.bak"]);
    assert!(policy(&full(), &value).unwrap().skip.is_empty());
    assert!(!policy(&full(), &value).unwrap().skip_ignored);
    let enabled = format!("skip_ignored = true\n{}", full());
    assert!(policy(&enabled, &value).unwrap().skip_ignored);
    assert!(policy(&format!("skip_ignored = 1\n{}", full()), &value).is_err());
    for bad in ["\"\"", "\"  \"", "\"a\\nb\""] {
        let text = format!("skip = [{bad}]\n{}", full());
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadSkipPattern(_)))
            ),
            "{bad}"
        );
    }
}

#[test]
fn review_patterns_are_read_and_an_empty_or_split_one_is_refused() {
    let read = policy(
        &format!("review = [\"dist/\", \".env.example\"]\n{}", full()),
        &value,
    )
    .unwrap();
    assert_eq!(read.review, ["dist/", ".env.example"]);
    for bad in ["\"\"", "\"  \"", "\"a\\nb\""] {
        let text = format!("review = [{bad}]\n{}", full());
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadReviewPattern(_)))
            ),
            "{bad}"
        );
    }
}

#[test]
fn a_grant_at_the_workspace_path_is_refused() {
    let text = full().replace("guest = \"/vendor\"", "guest = \"/work\"");
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::GuestPath(_)))
    ));
}

#[test]
fn a_secret_with_no_value_is_secret_missing() {
    let none = |_: &str| Ok(None);
    let error = policy(&full(), &none).unwrap_err();
    assert_eq!(error.code(), ErrorCode::SecretMissing);
}

#[test]
fn a_secret_that_cannot_be_read_is_refused_with_the_reason() {
    let broken = |_: &str| Err("readable by others".to_string());
    match policy(&full(), &broken) {
        Err(Error::PolicyInvalid(PolicyProblem::SecretUnreadable { name, detail })) => {
            assert_eq!(name, "CRATES_TOKEN");
            assert_eq!(detail, "readable by others");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_secret_bound_to_a_host_that_is_not_allowed_is_refused() {
    let text = full().replace(
        "hosts = [\"crates.io\"]\n",
        "hosts = [\"elsewhere.example\"]\n",
    );
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(
            PolicyProblem::BindingOutsideHosts { .. }
        ))
    ));
}

#[test]
fn the_secret_value_is_never_printed_by_the_policy() {
    let policy = policy(&full(), &value).unwrap();
    assert!(!format!("{policy:?}").contains("token-value"));
}

#[test]
fn zero_memory_and_zero_processors_are_refused() {
    let text = full().replace("memory_mib = 512", "memory_mib = 0");
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::NoMemory))
    ));
    let text = full().replace("cpus = 2", "cpus = 0");
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::NoCpus))
    ));
}

#[test]
fn the_schema_describes_exactly_the_keys_the_parser_reads() {
    let schema = schema();
    let keys = |node: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = node["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(
        keys(&schema),
        [
            "cpus",
            "grants",
            "hosts",
            "memory_mib",
            "ports",
            "proxy_port",
            "review",
            "secrets",
            "skip",
            "skip_ignored",
            "sockets",
            "toolchains"
        ]
    );
    assert_eq!(
        keys(&schema["properties"]["sockets"]["items"]),
        ["path", "port"]
    );
    assert_eq!(
        keys(&schema["properties"]["grants"]["items"]),
        ["access", "guest", "host"]
    );
    assert_eq!(
        keys(&schema["properties"]["secrets"]["items"]),
        ["hosts", "name"]
    );
    assert_eq!(schema["additionalProperties"], serde_json::json!(false));
    assert_eq!(
        schema["required"],
        serde_json::json!(["memory_mib", "cpus"])
    );
}

/// The default policy: the workspace alone, and sizes from the machine.
#[cfg(unix)]
#[test]
fn the_default_policy_is_the_workspace_alone() {
    let file = poet_sandbox_policy::default_file(16);
    assert_eq!(file.cpus, 8);
    assert!(file.grants.is_empty() && file.network == poet_sandbox::NetworkSection::default());
    assert_eq!(poet_sandbox_policy::default_file(1).cpus, 1);
    assert_eq!(poet_sandbox_policy::default_file(6).cpus, 3);
    let home = std::env::temp_dir();
    let policy = Policy::from_file(file, &context(&home, &value)).unwrap();
    assert!(policy.rules.hosts().is_empty());
}

/// The toolchains list: exact `KIND@VERSION` references of kinds potion serves, one for each kind.
#[test]
fn toolchains_are_read_and_a_bad_or_second_one_for_a_tool_is_refused() {
    let read = policy(
        &format!("toolchains = [\"node@26.14.0\", \"go@1.27.4\"]\n{}", full()),
        &value,
    )
    .unwrap();
    let tools: Vec<String> = read.toolchains.iter().map(|r| r.to_string()).collect();
    assert_eq!(tools, ["node@26.14.0", "go@1.27.4"]);
    for bad in [
        "\"node\"",
        "\"Node@1\"",
        "\"node@26\"",
        "\"gcc@16.2.0\"",
        "\"node@26.14.0\", \"node@26.15.0\"",
    ] {
        let text = format!("toolchains = [{bad}]\n{}", full());
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadToolchain(_)))
            ),
            "{bad}"
        );
    }
}

/// Host ports: `127.0.0.1:PORT`, once each; not 0 or the guest's proxy port.
#[test]
fn ports_are_read_and_another_address_zero_the_proxy_port_or_twice_is_refused() {
    let read = policy(
        &format!(
            "ports = [\"127.0.0.1:11434\", \"127.0.0.1:5432\"]\n{}",
            full()
        ),
        &value,
    )
    .unwrap();
    assert_eq!(read.ports, [11434, 5432]);
    for bad in [
        "\"0.0.0.0:80\"",
        "\"127.0.0.1:0\"",
        "\"127.0.0.1:27631\"",
        "\"127.0.0.1:99999\"",
        "\"127.0.0.1:1\", \"127.0.0.1:1\"",
        "\"localhost:80\"",
    ] {
        let text = format!("ports = [{bad}]\n{}", full());
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadPort(_)))
            ),
            "{bad}"
        );
    }
}

/// Host sockets: a path under `~/` is made absolute, and a port that is 0, the proxy
/// port, a host port or another socket's is refused, as a relative path is.
#[test]
fn sockets_are_read_and_a_taken_port_or_a_relative_path_is_refused() {
    let read = policy(
        &format!(
            "ports = [\"127.0.0.1:5432\"]\n{}\n[[sockets]]\npath = \"~/run/db.sock\"\nport = 7000\n",
            full()
        ),
        &value,
    )
    .unwrap();
    assert_eq!(
        read.sockets,
        [poet_sandbox::HostSocket {
            path: PathBuf::from("/home/u/run/db.sock"),
            port: 7000
        }]
    );
    for (bad, port) in [
        ("/run/a.sock", "0"),
        ("/run/a.sock", "27631"),
        ("/run/a.sock", "5432"),
    ] {
        let text = format!(
            "ports = [\"127.0.0.1:5432\"]\n{}\n[[sockets]]\npath = \"{bad}\"\nport = {port}\n",
            full()
        );
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadPort(_)))
            ),
            "{port}"
        );
    }
    let twice = format!(
        "{}\n[[sockets]]\npath = \"/a.sock\"\nport = 7\n[[sockets]]\npath = \"/b.sock\"\nport = 7\n",
        full()
    );
    assert!(matches!(
        policy(&twice, &value),
        Err(Error::PolicyInvalid(PolicyProblem::BadPort(_)))
    ));
    let relative = format!("{}\n[[sockets]]\npath = \"run/a.sock\"\nport = 7\n", full());
    assert!(matches!(
        policy(&relative, &value),
        Err(Error::PolicyInvalid(PolicyProblem::BadSocketPath(_)))
    ));
}

/// The guest's proxy port: 27631 by default, any other port when set, and never a host port.
#[test]
fn the_proxy_port_is_the_default_or_the_policy_s_and_no_host_port_may_be_it() {
    let read = policy(&full(), &value).unwrap();
    assert_eq!(read.proxy_port, poet_sandbox::DEFAULT_PROXY_PORT);
    assert_eq!(poet_sandbox::DEFAULT_PROXY_PORT, 27631);

    // 8080, where mlx_lm.server listens by default, is an ordinary port to grant.
    let text = format!("ports = [\"127.0.0.1:8080\"]\n{}", full());
    assert_eq!(policy(&text, &value).unwrap().ports, [8080]);

    let text = format!(
        "proxy_port = 3128\nports = [\"127.0.0.1:27631\"]\n{}",
        full()
    );
    let read = policy(&text, &value).unwrap();
    assert_eq!((read.proxy_port, read.ports), (3128, vec![27631]));

    let text = format!(
        "proxy_port = 3128\nports = [\"127.0.0.1:3128\"]\n{}",
        full()
    );
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::BadPort(_)))
    ));
    let text = format!("proxy_port = 0\n{}", full());
    assert!(matches!(
        policy(&text, &value),
        Err(Error::PolicyInvalid(PolicyProblem::BadProxyPort(0)))
    ));
    for bad in ["65536", "-1", "\"3128\""] {
        let text = format!("proxy_port = {bad}\n{}", full());
        assert!(policy(&text, &value).is_err(), "{bad}");
    }
}

#[test]
fn a_host_entry_is_a_name_a_suffix_pattern_or_any_host_and_nothing_else() {
    let text = full().replace(
        "hosts = [\"crates.io\", \"static.crates.io\"]",
        "hosts = [\"crates.io\", \"*.github.com\", \"*\"]",
    );
    let read = policy(&text, &value).unwrap();
    let entries: Vec<String> = read.rules.hosts().iter().map(|rule| rule.text()).collect();
    assert_eq!(entries, ["crates.io", "*.github.com", "*"]);

    for bad in ["api.*.com", "*x.com", "*.*.example", "foo.*", "**"] {
        let text = full().replace(
            "hosts = [\"crates.io\", \"static.crates.io\"]",
            &format!("hosts = [\"{bad}\"]"),
        );
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadHost(ref name))) if name == bad
            ),
            "{bad:?} is refused as a bad host"
        );
    }
}

#[test]
fn a_secret_bound_to_a_pattern_or_to_any_host_is_refused() {
    for pattern in ["*.crates.io", "*"] {
        let text = full().replace(
            "hosts = [\"crates.io\"]\n",
            &format!("hosts = [\"{pattern}\"]\n"),
        );
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadHost(ref name))) if name == pattern
            ),
            "{pattern} is refused in a binding"
        );
    }
}

/// The network section is `poet-proxy`'s: the policy holds the section `poet-proxy`'s parser reads
/// from the same two keys, and refuses a section with the identity `poet-proxy` gives, so there is
/// one parser and one matcher of hosts.
#[test]
fn the_network_section_is_the_one_poet_proxy_reads_and_refuses() {
    let sections = [
        "hosts = [\"crates.io\", \"*.github.com\", \"*\"]\n",
        "hosts = [\"crates.io\"]\n[[secrets]]\nname = \"T\"\nhosts = [\"Crates.IO\"]\n",
        "",
        "hosts = [\"api.*.com\"]\n",
        "hosts = [\"*.crates.io\"]\n[[secrets]]\nname = \"T\"\nhosts = [\"a.crates.io\"]\n",
        "[[secrets]]\nname = \"bad-name\"\nhosts = []\n",
        "[[secrets]]\nname = \"T\"\nhosts = [\"*\"]\n",
    ];
    for section in sections {
        let text = format!("memory_mib = 1\ncpus = 1\n{section}");
        let problem = |error: Error| match error {
            Error::PolicyInvalid(problem) => problem,
            other => panic!("{section}: {other:?}"),
        };
        let ours = parse(&text).map(|file| file.network).map_err(problem);
        match poet_proxy_toml::parse(section) {
            Ok(theirs) => assert_eq!(ours, Ok(theirs), "{section}"),
            Err(poet_proxy_toml::Error::Rule(rule)) => {
                assert_eq!(ours, Err(problem(Error::from(rule))), "{section}")
            }
            Err(poet_proxy_toml::Error::Syntax(_)) => unreachable!("{section}"),
        }
    }
}

/// A section that is not of the section's shape is a syntax fault that names the key, as
/// `poet-proxy` reports it, and a fault of the other keys is reported before it.
#[test]
fn a_section_of_the_wrong_shape_is_a_syntax_fault_and_the_other_keys_come_first() {
    for section in ["hosts = \"crates.io\"\n", "[[secrets]]\nname = \"T\"\n"] {
        let text = format!("memory_mib = 1\ncpus = 1\n{section}");
        match parse(&text) {
            Err(Error::PolicyInvalid(PolicyProblem::Syntax(_))) => {}
            other => panic!("{section}: {other:?}"),
        }
    }
    let text = "memory_mib = 1\ncpus = 1\nhosts = [\"bad host\"]\nmode = 1\n";
    match parse(text) {
        Err(Error::PolicyInvalid(PolicyProblem::Syntax(detail))) => {
            assert!(detail.contains("mode"), "{detail}")
        }
        other => panic!("{other:?}"),
    }
}

/// The section is checked before any secret's value is asked for, so the secret store is never
/// asked about a name that is not valid or a secret bound to a host that is not allowed.
#[test]
fn the_store_is_never_asked_about_a_secret_the_section_refuses() {
    let asked = std::cell::RefCell::new(Vec::<String>::new());
    let source = |name: &str| -> Result<Option<Vec<u8>>, String> {
        asked.borrow_mut().push(name.to_string());
        Ok(Some(b"v".to_vec()))
    };
    for (from, to) in [
        ("name = \"CRATES_TOKEN\"", "name = \"BAD-NAME\""),
        (
            "hosts = [\"crates.io\"]\n",
            "hosts = [\"elsewhere.example\"]\n",
        ),
    ] {
        let text = full().replace(from, to);
        assert_eq!(
            policy(&text, &source).unwrap_err().code(),
            ErrorCode::PolicyInvalid
        );
    }
    assert!(asked.borrow().is_empty(), "{:?}", asked.borrow());
}

/// A host name has at most 253 characters, in the schema as in the parser. The schema once took
/// 254 and 255, which the parser refused.
#[test]
fn a_host_name_longer_than_253_characters_is_refused_by_the_schema_and_the_parser() {
    let validator = jsonschema::validator_for(&schema()).unwrap();
    let label = "a".repeat(63);
    for length in [253, 254, 255] {
        // Four labels of 63 characters are 255 with their dots; cut, the last label is shorter.
        let mut name = [label.as_str(); 4].join(".");
        name.truncate(length);
        let document = serde_json::json!({"memory_mib": 1, "cpus": 1, "hosts": [name]});
        let text = format!("memory_mib = 1\ncpus = 1\nhosts = [\"{name}\"]\n");
        let accepted = length <= 253;
        assert_eq!(validator.is_valid(&document), accepted, "{length}");
        assert_eq!(parse(&text).is_ok(), accepted, "{length}");
    }
}

/// Which policy a run reads: a file given wins, then standard input when it carries one,
/// then the workspace's file when it is there, then the default.
#[test]
fn the_source_of_a_policy_is_the_file_then_standard_input_then_the_workspace_then_the_default() {
    use poet_sandbox_policy::Source;
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("policy.toml");
    let given = dir.path().join("given.toml");
    assert_eq!(Source::find(None, false, Some(&workspace)), Source::Default);
    std::fs::write(&workspace, "x").unwrap();
    assert_eq!(
        Source::find(None, false, Some(&workspace)),
        Source::Workspace(workspace.clone())
    );
    assert_eq!(
        Source::find(None, true, Some(&workspace)),
        Source::StandardInput
    );
    assert_eq!(
        Source::find(Some(&given), true, Some(&workspace)),
        Source::File(given.clone())
    );
    assert_eq!(Source::find(None, false, None), Source::Default);
    assert_eq!(
        Source::Workspace(workspace.clone()).lock(),
        Some(dir.path().join("policy.lock"))
    );
    assert_eq!(Source::Default.lock(), None);
    let names: Vec<&str> = [
        Source::File(given),
        Source::StandardInput,
        Source::Workspace(workspace),
        Source::Default,
    ]
    .iter()
    .map(Source::name)
    .collect();
    assert_eq!(names, ["file", "standard_input", "workspace", "default"]);
}

/// The file `policy init` writes reads back as the default policy.
#[test]
fn the_default_text_reads_as_the_default_policy() {
    let text = poet_sandbox_policy::default_text(8);
    assert_eq!(parse(&text).unwrap(), poet_sandbox_policy::default_file(8));
    assert!(text.contains("# [[sockets]]"));
}

/// A policy names no guest image: the world's root is `poet-sandbox-packs`'s userland pack, so an
/// `image_digest` is an unknown key, refused like any other.
#[test]
fn a_policy_that_names_an_image_is_refused() {
    let text = format!("image_digest = \"{DIGEST}\"\n{}", full());
    assert!(parse(&text).is_err());
    assert!(!poet_sandbox_policy::default_text(4).contains("image_digest"));
}

/// The text with detected packs reads back with exactly those packs, and with none it is the
/// default text.
#[test]
fn the_text_with_detected_toolchains_reads_back_with_them() {
    let detected = [
        poet_sandbox_policy::Detected {
            tool: "rust".into(),
            version: "1.100.1".into(),
            file: "Cargo.toml".into(),
            pinned: false,
        },
        poet_sandbox_policy::Detected {
            tool: "go".into(),
            version: "1.99.0".into(),
            file: "go.mod".into(),
            pinned: true,
        },
    ];
    let proposal = poet_sandbox_policy::Proposal {
        toolchains: detected.to_vec(),
        ..Default::default()
    };
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(
        text.contains("\"go@1.99.0\",   # from go.mod, which pins it"),
        "{text}"
    );
    let file = poet_sandbox_policy::parse(&text).unwrap();
    assert_eq!(file.toolchains, ["rust@1.100.1", "go@1.99.0"]);
    assert_eq!(
        poet_sandbox_policy::proposed_text(4, &poet_sandbox_policy::Proposal::default()),
        poet_sandbox_policy::default_text(4)
    );
}

/// The text with the first commented `hosts` line, and every proposed `[[secrets]]` block,
/// uncommented: what the user gets by removing their `#`.
#[cfg(unix)]
fn uncommented(text: &str) -> String {
    let mut out = String::new();
    let mut hosts_done = false;
    let mut secret_lines = 0;
    for line in text.lines() {
        let line = if !hosts_done && line.starts_with("# hosts = [") {
            hosts_done = true;
            &line[2..]
        } else if line.starts_with("# [[secrets]]            # proposed") {
            secret_lines = 2;
            &line[2..]
        } else if secret_lines > 0 {
            secret_lines -= 1;
            &line[2..]
        } else {
            line
        };
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[test]
fn a_proposed_name_stays_in_comments_even_with_a_line_break() {
    let proposal = poet_sandbox_policy::Proposal {
        secrets: vec![poet_sandbox_policy::ProposedSecret {
            name: "FIRST\nother = true".into(),
            hosts: vec![],
        }],
        ..Default::default()
    };
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(!text.lines().any(|line| line.starts_with("other")));
    let file = poet_sandbox_policy::parse(&text).unwrap();
    assert!(file.network == poet_sandbox::NetworkSection::default());
}

/// The registry hosts of each detected toolchain and the remote's host are proposed on one
/// commented line, with a git token bound to the remote's host; the file as written allows nothing.
#[cfg(unix)]
#[test]
fn the_proposed_hosts_are_written_out_but_not_allowed() {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("Cargo.toml", "[package]\n"),
        ("package.json", "{}"),
        ("go.mod", "module x\n"),
    ] {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::write(
        dir.path().join(".git/config"),
        "[remote \"origin\"]\n\turl = git@github.com:o/r.git\n",
    )
    .unwrap();
    let proposal = poet_sandbox_policy::propose(dir.path());
    let hosts: Vec<&str> = proposal.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(
        hosts,
        [
            "index.crates.io",
            "static.crates.io",
            "registry.npmjs.org",
            "proxy.golang.org",
            "sum.golang.org",
            "github.com"
        ]
    );
    let remote = proposal.git_remote.as_ref().unwrap();
    assert_eq!(
        remote.https_url.as_deref(),
        Some("https://github.com/o/r.git")
    );
    assert_eq!(proposal.secrets[0].name, poet_sandbox_policy::GIT_TOKEN);

    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(
        text.contains("in the guest use https://github.com/o/r.git"),
        "{text}"
    );
    let written = poet_sandbox_policy::parse(&text).unwrap();
    assert!(
        written.network == poet_sandbox::NetworkSection::default(),
        "{text}"
    );
    assert_eq!(written.toolchains.len(), 4);

    let allowed = poet_sandbox_policy::parse(&uncommented(&text)).unwrap();
    let entries: Vec<String> = allowed.network.hosts().iter().map(|h| h.text()).collect();
    assert_eq!(entries, hosts);
    let bindings = allowed.network.bindings();
    assert_eq!(bindings.len(), 1, "{}", uncommented(&text));
    assert_eq!(bindings[0].name, "GIT_TOKEN");
    let bound: Vec<&str> = bindings[0].hosts.iter().map(|h| h.as_str()).collect();
    assert_eq!(bound, ["github.com"]);
    let home = dir.path();
    let secret = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(Some(b"value".to_vec())) };
    let context = poet_sandbox_policy::Context {
        home,
        secret: &secret,
    };
    assert!(poet_sandbox_policy::Policy::from_file(allowed, &context).is_ok());
}

/// The folder a Cargo path dependency needs is proposed as a commented read-only grant, at the place
/// the guest resolves the path; the file as written grants nothing, and each block uncommented is a
/// grant the sandbox's rules accept.
#[cfg(unix)]
#[test]
fn a_path_dependency_is_proposed_as_a_read_only_grant_but_not_granted() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "app/Cargo.toml",
        "[package]\nname = \"app\"\n[dependencies]\nvendor = { path = \"../vendor/src\" }\n",
    );
    write("vendor/src/Cargo.toml", "[package]\nname = \"vendor\"\n");
    let project = dir.path().join("app");
    let proposal = poet_sandbox_policy::propose(&project);
    assert_eq!(proposal.grants.len(), 1, "{proposal:?}");
    assert_eq!(proposal.grants[0].guest, "/vendor/src");
    assert_eq!(proposal.grants[0].dependency, "vendor");

    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(poet_sandbox_policy::parse(&text).unwrap().grants.is_empty());
    let granted: String = text
        .lines()
        .map(|line| {
            let uncomment = line.starts_with("# [[grants]]")
                || line.starts_with("# host = \"/")
                || line.starts_with("# guest = \"/vendor")
                || line.starts_with("# access = \"ro\"");
            format!("{}\n", if uncomment { &line[2..] } else { line })
        })
        .collect();
    let file = poet_sandbox_policy::parse(&granted).unwrap();
    assert_eq!(file.grants.len(), 1, "{granted}");
    let secret = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(None) };
    let context = poet_sandbox_policy::Context {
        home: dir.path(),
        secret: &secret,
    };
    let policy = poet_sandbox_policy::Policy::from_file(file, &context).unwrap();
    assert_eq!(policy.grants[0].access, Access::ReadOnly);
    assert_eq!(policy.grants[0].guest, "/vendor/src");
    assert_eq!(
        policy.grants[0].host,
        std::fs::canonicalize(dir.path().join("vendor/src")).unwrap()
    );
}

/// A folder whose path holds a line break or a quote is not written into the policy, so nothing
/// read from the project's surroundings can end a comment or a string; it is named as left out.
#[cfg(unix)]
#[test]
fn a_dependency_whose_path_cannot_be_written_safely_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("we\nird/app");
    let vendor = dir.path().join("we\nird/vendor");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&vendor).unwrap();
    std::fs::write(
        app.join("Cargo.toml"),
        "[dependencies]\nvendor = { path = \"../vendor\" }\n",
    )
    .unwrap();
    std::fs::write(vendor.join("Cargo.toml"), "[package]\nname = \"vendor\"\n").unwrap();
    let proposal = poet_sandbox_policy::propose(&app);
    assert!(proposal.grants.is_empty(), "{proposal:?}");
    assert_eq!(proposal.grants_left_out.len(), 1);
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(
        poet_sandbox_policy::parse(&text).is_ok() && !text.contains("we\nird\n"),
        "{text}"
    );
    for line in text.lines() {
        assert!(
            line.is_empty() || line.starts_with('#') || !line.contains("we"),
            "{line}"
        );
    }
}

/// A backslash in a host path, which every Windows path has and a Unix folder name may have, is
/// written escaped, so the block uncommented reads back the same folder.
#[cfg(unix)]
#[test]
fn a_backslash_in_a_host_path_is_written_escaped_and_reads_back() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("we\\ird/app");
    let vendor = dir.path().join("we\\ird/vendor");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&vendor).unwrap();
    std::fs::write(
        app.join("Cargo.toml"),
        "[dependencies]\nvendor = { path = \"../vendor\" }\n",
    )
    .unwrap();
    std::fs::write(vendor.join("Cargo.toml"), "[package]\nname = \"vendor\"\n").unwrap();
    let proposal = poet_sandbox_policy::propose(&app);
    assert_eq!(proposal.grants.len(), 1, "{proposal:?}");
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    let granted: String = text
        .lines()
        .map(|line| {
            let uncomment = line.starts_with("# [[grants]]")
                || line.starts_with("# host = \"/")
                || line.starts_with("# guest = \"/")
                || line.starts_with("# access = \"ro\"");
            format!("{}\n", if uncomment { &line[2..] } else { line })
        })
        .collect();
    let file = poet_sandbox_policy::parse(&granted).unwrap();
    assert_eq!(file.grants.len(), 1, "{granted}");
    assert_eq!(
        std::path::Path::new(&file.grants[0].host),
        proposal.grants[0].host
    );
}

/// A dependency named with a line break cannot end the comment that names it.
#[test]
fn a_dependency_name_with_a_line_break_stays_in_its_comment() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    let vendor = dir.path().join("vendor");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(&vendor).unwrap();
    std::fs::write(
        app.join("Cargo.toml"),
        "[dependencies]\n\"a\\nb = 1\" = { path = \"../vendor\" }\n",
    )
    .unwrap();
    std::fs::write(vendor.join("Cargo.toml"), "[package]\nname = \"vendor\"\n").unwrap();
    let proposal = poet_sandbox_policy::propose(&app);
    assert_eq!(proposal.grants.len(), 1, "{proposal:?}");
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(text.contains("path dependency a\\nb = 1"), "{text}");
    assert!(poet_sandbox_policy::parse(&text).unwrap().grants.is_empty());
}

/// A remote on a port the relay does not carry proposes no host and says why; a project with no
/// remote and no toolchain gets the default text.
#[test]
fn a_remote_on_another_port_is_named_and_not_proposed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::write(
        dir.path().join(".git/config"),
        "[remote \"origin\"]\n\turl = https://git.example.org:8443/r\n",
    )
    .unwrap();
    let proposal = poet_sandbox_policy::propose(dir.path());
    assert!(proposal.hosts.is_empty() && proposal.secrets.is_empty());
    let text = poet_sandbox_policy::proposed_text(4, &proposal);
    assert!(
        text.contains("on port 8443, which the relay does not carry"),
        "{text}"
    );
    let empty = tempfile::tempdir().unwrap();
    let proposal = poet_sandbox_policy::propose(empty.path());
    assert_eq!(
        poet_sandbox_policy::proposed_text(4, &proposal),
        poet_sandbox_policy::default_text(4)
    );
}

/// ADR 8d5k: a policy path is absolute by the policy's own rule, so each of these is accepted on
/// every system, Windows included.
#[test]
fn an_absolute_policy_path_is_accepted_on_every_system() {
    for path in ["/data/cache", r"C:\data\cache", "C:/data/cache", "~/vendor"] {
        let text = full().replace(
            "host = \"~/vendor\"",
            &format!("host = \"{}\"", path.replace('\\', "\\\\")),
        );
        assert!(policy(&text, &value).is_ok(), "{path} should be accepted");
    }
}

/// ADR 8d5k: a relative path is refused on every system, a drive name without its separator too.
#[test]
fn a_relative_policy_path_is_refused_on_every_system() {
    for path in ["data/cache", "./data", r"C:data", "C"] {
        let text = full().replace("host = \"~/vendor\"", &format!("host = \"{path}\""));
        assert!(
            matches!(
                policy(&text, &value),
                Err(Error::PolicyInvalid(PolicyProblem::BadGrantPath(_)))
            ),
            "{path} should be refused"
        );
    }
}

/// ADR ebds: inline `--allow-host` and `--secret` grants merge through `poet-proxy` validation,
/// allow wildcards on hosts, refuse wildcards on secret bindings, deduplicate hosts, and read
/// secret values from the caller's secret store only.
#[test]
fn inline_grants_merge_and_enforce_poet_proxy_rules() {
    let mut file = poet_sandbox_policy::default_file(4);
    file.apply_inline_grants(
        &[
            "crates.io".into(),
            "*.github.com".into(),
            "crates.io".into(),
        ],
        &[(
            "GITHUB_TOKEN".into(),
            vec!["api.github.com".into(), "uploads.github.com".into()],
        )],
    )
    .expect("valid inline grants");
    let host_texts: Vec<String> = file.network.hosts().iter().map(|h| h.text()).collect();
    assert_eq!(
        host_texts,
        [
            "crates.io",
            "*.github.com",
            "api.github.com",
            "uploads.github.com"
        ]
    );
    assert_eq!(file.network.bindings().len(), 1);
    assert_eq!(file.network.bindings()[0].name, "GITHUB_TOKEN");

    // Secret values come from the secret store; a missing secret fails with secret_missing.
    let missing = Policy::from_file(
        file.clone(),
        &Context {
            home: Path::new("/home/u"),
            secret: &|_| Ok(None),
        },
    );
    assert_eq!(missing.unwrap_err().code(), ErrorCode::SecretMissing);

    // With the store supplying the value, Policy::from_file succeeds and binds the secret.
    let built = Policy::from_file(
        file,
        &Context {
            home: Path::new("/home/u"),
            secret: &|name| {
                assert_eq!(name, "GITHUB_TOKEN");
                Ok(Some(b"stored-token".to_vec()))
            },
        },
    )
    .expect("secret from store");
    assert_eq!(built.rules.hosts().len(), 4);
    assert_eq!(built.rules.bindings().len(), 1);

    // Wildcards in secret bindings are refused as bad hosts.
    let mut wildcard_secret = poet_sandbox_policy::default_file(4);
    let err = wildcard_secret
        .apply_inline_grants(&[], &[("TOKEN".into(), vec!["*.github.com".into()])])
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::PolicyInvalid);

    // Invalid secret names and invalid host rules are refused with policy_invalid.
    let mut bad_name = poet_sandbox_policy::default_file(4);
    let err = bad_name
        .apply_inline_grants(&[], &[("bad-name".into(), vec!["api.github.com".into()])])
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::PolicyInvalid);

    let mut bad_host = poet_sandbox_policy::default_file(4);
    let err = bad_host
        .apply_inline_grants(&["https://crates.io".into()], &[])
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::PolicyInvalid);

    // Zero-config policy detects Rust, Go, Node and Python markers and honors detect_toolchains=false.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    std::fs::write(dir.path().join("go.mod"), "module x\n\ngo 1.27.4\n").unwrap();
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    std::fs::write(dir.path().join(".python-version"), "3.13.18\n").unwrap();
    let (auto, detected) = poet_sandbox_policy::zero_config_file(4, dir.path(), true);
    assert!(auto.network.hosts().is_empty(), "offline by default");
    assert!(detected.iter().any(|d| d.tool == "rust"));
    assert!(detected.iter().any(|d| d.tool == "userland"));
    assert!(detected.iter().any(|d| d.tool == "go"));
    assert!(detected.iter().any(|d| d.tool == "node"));
    assert!(detected.iter().any(|d| d.tool == "python"));
    assert_eq!(auto.toolchains.len(), detected.len());

    let (bare, empty) = poet_sandbox_policy::zero_config_file(4, dir.path(), false);
    assert!(bare.toolchains.is_empty());
    assert!(empty.is_empty());
}

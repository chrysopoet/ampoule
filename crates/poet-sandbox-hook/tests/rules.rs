use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use poet_sandbox_hook::seed::Language;
use poet_sandbox_hook::{
    decide, hook_answer, parse_hook_input, report_json, report_text, run, Config, Counts, Error,
    Exit, Finished, Host, Pass, PolicyState, RunRequest, Seed, SeedRequest, SeedStatus,
    SessionEvent, SessionRequest, Stream, Verdict,
};
use serde_json::{json, Map};

struct FakeHost {
    git_root: Option<PathBuf>,
    git_roots: BTreeMap<PathBuf, PathBuf>,
    dirs: BTreeSet<PathBuf>,
    policy: Option<PolicyState>,
    files: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
    repo_files: Vec<String>,
    seeds: RefCell<Vec<Seed>>,
    sessions: RefCell<Vec<SessionRequest>>,
    seed_requests: RefCell<Vec<SeedRequest>>,
    deleted_kept: RefCell<Vec<String>>,
    deleted_seeds: RefCell<Vec<String>>,
    fail_fill_for: RefCell<BTreeSet<String>>,
    fill_stderr: RefCell<String>,
    fill_policy_line: RefCell<Option<String>>,
    session_error: RefCell<Option<Error>>,
    run_exit: RefCell<Exit>,
    run_changes: RefCell<(Counts, BTreeSet<String>, Counts)>,
    run_policy_line: RefCell<Option<String>>,
    condenser_prefix: Option<String>,
    counter: RefCell<usize>,
}

impl FakeHost {
    fn repo(root: &str) -> Self {
        Self {
            git_root: Some(PathBuf::from(root)),
            git_roots: BTreeMap::new(),
            dirs: BTreeSet::new(),
            policy: Some(PolicyState::Present(PathBuf::from("/ws/policy.toml"))),
            files: RefCell::new(BTreeMap::new()),
            repo_files: Vec::new(),
            seeds: RefCell::new(Vec::new()),
            sessions: RefCell::new(Vec::new()),
            seed_requests: RefCell::new(Vec::new()),
            deleted_kept: RefCell::new(Vec::new()),
            deleted_seeds: RefCell::new(Vec::new()),
            fail_fill_for: RefCell::new(BTreeSet::new()),
            fill_stderr: RefCell::new("fill error: offline\n".into()),
            fill_policy_line: RefCell::new(None),
            session_error: RefCell::new(None),
            run_exit: RefCell::new(Exit::Code(0)),
            run_changes: RefCell::new((Counts::default(), BTreeSet::new(), Counts::default())),
            run_policy_line: RefCell::new(None),
            condenser_prefix: None,
            counter: RefCell::new(0),
        }
    }

    fn with_file(self, path: impl AsRef<Path>, content: &str) -> Self {
        self.files
            .borrow_mut()
            .insert(path.as_ref().to_path_buf(), content.as_bytes().to_vec());
        self
    }

    fn with_repo_files(mut self, files: &[&str]) -> Self {
        self.repo_files = files.iter().map(|s| (*s).to_string()).collect();
        self
    }

    fn with_policy(mut self, state: PolicyState) -> Self {
        self.policy = Some(state);
        self
    }

    fn with_dir(mut self, dir: impl AsRef<Path>, git_root: Option<&str>) -> Self {
        let dir = dir.as_ref().to_path_buf();
        self.dirs.insert(dir.clone());
        if let Some(root) = git_root {
            self.git_roots.insert(dir, PathBuf::from(root));
        }
        self
    }
}

impl Host for FakeHost {
    fn git_root(&self, dir: &Path) -> Option<PathBuf> {
        if !self.git_roots.is_empty() || self.dirs.contains(dir) {
            if let Some(root) = self.git_roots.get(dir) {
                return Some(root.clone());
            }
            if self.dirs.contains(dir) {
                return None;
            }
        }
        self.git_root.clone()
    }

    fn canonical_dir(&self, dir: &Path) -> Option<PathBuf> {
        self.dirs.contains(dir).then(|| dir.to_path_buf())
    }

    fn policy(&self, _root: &Path) -> Result<PolicyState, Error> {
        self.policy
            .clone()
            .ok_or_else(|| Error::PoetSandboxUnavailable("no poet-sandbox".into()))
    }

    fn session(
        &self,
        request: &SessionRequest,
        event: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), Error> {
        self.sessions.borrow_mut().push(request.clone());
        if let Some(err) = self.session_error.borrow().clone() {
            return Err(err);
        }
        let mut n = self.counter.borrow_mut();
        *n += 1;
        let kept_id = format!("{:032x}", *n);
        let script = request.argv.get(2).cloned().unwrap_or_default();

        // Fill sessions start with "set -u\nskel=/tmp/poet-sandbox-seed-"
        if script.contains("skel=/tmp/poet-sandbox-seed-") {
            let should_fail = self
                .fail_fill_for
                .borrow()
                .iter()
                .any(|needle| script.contains(needle));
            if should_fail {
                event(SessionEvent::Output(
                    Stream::Stderr,
                    self.fill_stderr.borrow().clone(),
                ));
                event(SessionEvent::Exited(Exit::Code(1)));
            } else {
                event(SessionEvent::Output(Stream::Stdout, "filled\n".into()));
                event(SessionEvent::Exited(Exit::Code(0)));
            }
            event(SessionEvent::Finished(Finished {
                kept: Some(kept_id),
                changes: Counts::default(),
                paths: BTreeSet::new(),
                ignored: Counts::default(),
                policy_line: self.fill_policy_line.borrow().clone(),
                receipt: r#"{"receipt":{},"signature":{}}"#.into(),
            }));
            return Ok(());
        }

        event(SessionEvent::Output(Stream::Stdout, "ran command\n".into()));
        event(SessionEvent::Exited(self.run_exit.borrow().clone()));
        let (changes, paths, ignored) = self.run_changes.borrow().clone();
        event(SessionEvent::Finished(Finished {
            kept: Some(kept_id),
            changes,
            paths,
            ignored,
            policy_line: self.run_policy_line.borrow().clone(),
            receipt: r#"{"receipt":{"ok":true},"signature":{"alg":"hybrid"}}"#.into(),
        }));
        Ok(())
    }

    fn patch(
        &self,
        _kept: &str,
        out: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Error> {
        let mut body = String::new();
        for p in paths {
            body.push_str(&format!("diff --git a/{p} b/{p}\n+changed\n"));
        }
        self.files
            .borrow_mut()
            .insert(out.to_path_buf(), body.into_bytes());
        Ok(BTreeSet::new())
    }

    fn delete_kept(&self, kept: &str) -> Result<(), Error> {
        self.deleted_kept.borrow_mut().push(kept.to_string());
        Ok(())
    }

    fn condense(&self, _command: &str, output: &str, _full: &Path) -> Option<String> {
        self.condenser_prefix
            .as_ref()
            .map(|p| format!("{p}{output}"))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), Error> {
        self.files
            .borrow_mut()
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.files.borrow().get(path).cloned())
    }

    fn repository_files(&self, _root: &Path) -> Result<Vec<String>, Error> {
        Ok(self.repo_files.clone())
    }

    fn seeds(&self, _root: &Path) -> Result<Vec<Seed>, Error> {
        Ok(self.seeds.borrow().clone())
    }

    fn make_seed(&self, request: &SeedRequest) -> Result<Seed, Error> {
        self.seed_requests.borrow_mut().push(request.clone());
        let mut n = self.counter.borrow_mut();
        *n += 1;
        let seed = Seed {
            digest: format!("{:064x}", *n),
            label: request.label.clone(),
        };
        self.seeds.borrow_mut().push(seed.clone());
        Ok(seed)
    }

    fn delete_seed(&self, _root: &Path, digest: &str) -> Result<(), Error> {
        self.deleted_seeds.borrow_mut().push(digest.to_string());
        self.seeds.borrow_mut().retain(|s| s.digest != digest);
        Ok(())
    }
}

fn call(cwd: &str, cmd: &str) -> poet_sandbox_hook::HookCall {
    let mut input = Map::new();
    input.insert("command".into(), json!(cmd));
    poet_sandbox_hook::HookCall {
        cwd: PathBuf::from(cwd),
        command: cmd.into(),
        tool_input: input,
        protocol: poet_sandbox_hook::HookProtocol::Standard,
    }
}

#[test]
fn compound_shell_commands_are_claimed_when_all_segments_are_allowed_or_neutral() {
    let cfg = Config::parse("hook.toml", r#"commands = ["cargo", "go", "pytest"]"#).unwrap();
    let host = FakeHost::repo("/repo");

    for cmd in [
        "cd crates/foo && cargo test 2>&1 | tail -n 20",
        "RUST_LOG=debug cargo clippy --all-targets && cargo test; echo done",
        "(cd pkg && go test ./...) | head -n 50",
        "timeout 60 pytest -q > out.log 2>&1",
    ] {
        assert!(
            matches!(
                decide(&cfg, &call("/repo", cmd), &host),
                Verdict::Claim { .. }
            ),
            "expected Claim for `{cmd}`"
        );
    }

    // Compound command containing an unconfigured non-neutral program passes through.
    assert_eq!(
        decide(
            &cfg,
            &call("/repo", "cargo test && git push origin main"),
            &host
        ),
        Verdict::Pass(Pass::NotNamed)
    );
    // Neutral helpers alone do not claim.
    assert_eq!(
        decide(
            &cfg,
            &call("/repo", "cd crates && ls -la | head -n 5"),
            &host
        ),
        Verdict::Pass(Pass::NotNamed)
    );
    // Malformed shell passes through.
    assert_eq!(
        decide(&cfg, &call("/repo", "cargo test \"unterminated"), &host),
        Verdict::Pass(Pass::InvalidShell)
    );
}

#[test]
fn wildcard_and_exclude_and_zero_config_policy_rules_work() {
    let cfg = Config::parse(
        "hook.toml",
        r#"
commands = ["*"]
exclude = ["git push", "ssh"]
"#,
    )
    .unwrap();
    let zero_host = FakeHost::repo("/repo").with_policy(PolicyState::NoWorkspace);

    assert_eq!(
        decide(&cfg, &call("/repo", "make check | tee log.txt"), &zero_host),
        Verdict::Claim {
            kind: "*".into(),
            root: PathBuf::from("/repo"),
        }
    );
    assert_eq!(
        decide(&cfg, &call("/repo", "cargo test && git push"), &zero_host),
        Verdict::Pass(Pass::Excluded)
    );
    assert_eq!(
        decide(&cfg, &call("/repo", "ssh prod uptime"), &zero_host),
        Verdict::Pass(Pass::Excluded)
    );

    let strict = Config::parse(
        "hook.toml",
        r#"
commands = ["cargo"]
require_policy = true
"#,
    )
    .unwrap();
    assert_eq!(
        decide(&strict, &call("/repo", "cargo test"), &zero_host),
        Verdict::Pass(Pass::NoPolicy)
    );
}

#[test]
fn hook_input_parsing_and_rewrite_preserve_extra_tool_input_fields() {
    let parsed = parse_hook_input(
        r#"{"tool_name":"Bash","cwd":"/repo","tool_input":{"command":"cd a && cargo test","timeout":5000}}"#,
    )
    .unwrap()
    .unwrap();
    let answer = hook_answer(&parsed, Path::new("/bin/poet-sandbox-hook"), "cargo");
    let updated = &answer["hookSpecificOutput"]["updatedInput"];
    assert_eq!(updated["timeout"], json!(5000));
    let rewritten = updated["command"].as_str().unwrap();
    assert!(rewritten.contains("'/bin/poet-sandbox-hook' run --dir '/repo' -- "));
    assert!(rewritten.contains("cd a && cargo test"));
    assert_eq!(parse_hook_input(r#"{"tool_name":"Read"}"#).unwrap(), None);
}

#[test]
fn camel_case_hook_input_parses_rewrites_and_skips_daemons() {
    let parsed = parse_hook_input(
        r#"{"hookEventName":"PreToolUse","cwd":"/repo","toolCall":{"id":"t1","name":"run_command","args":{"CommandLine":"cargo test && cargo clippy"}}}"#,
    )
    .unwrap()
    .unwrap();
    assert_eq!(parsed.protocol, poet_sandbox_hook::HookProtocol::CamelCase);
    let answer = hook_answer(&parsed, Path::new("/bin/poet-sandbox-hook"), "cargo test");
    assert_eq!(answer["decision"], json!("allow"));
    let rewritten = answer["overwrite"]["CommandLine"].as_str().unwrap();
    assert!(rewritten.contains("'/bin/poet-sandbox-hook' run --dir '/repo' -- "));
    assert!(rewritten.contains("cargo test && cargo clippy"));

    // Non-shell tool and daemon run_command are ignored.
    assert_eq!(
        parse_hook_input(r#"{"cwd":"/repo","toolCall":{"name":"read_file","args":{}}}"#).unwrap(),
        None
    );
    assert_eq!(
        parse_hook_input(
            r#"{"cwd":"/repo","toolCall":{"name":"run_command","args":{"CommandLine":"npm run dev","IsDaemon":true}}}"#
        )
        .unwrap(),
        None
    );
}

#[test]
fn rust_go_node_python_compound_command_creates_and_reuses_read_only_seeds() {
    let mut host = FakeHost::repo("/repo")
        .with_repo_files(&[
            "Cargo.toml",
            "Cargo.lock",
            "go.mod",
            "go.sum",
            "package.json",
            "package-lock.json",
            "uv.lock",
            "pyproject.toml",
        ])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file(
            "/repo/Cargo.lock",
            "version = 3\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        )
        .with_file("/repo/go.mod", "module example.com/demo\ngo 1.24\n")
        .with_file("/repo/go.sum", "example.com/dep v1.0.0 h1:abc=\n")
        .with_file("/repo/package.json", "{\"name\":\"demo\"}\n")
        .with_file("/repo/package-lock.json", "{\"lockfileVersion\":3}\n")
        .with_file("/repo/uv.lock", "version = 1\n")
        .with_file("/repo/pyproject.toml", "[project]\nname = \"demo\"\n");
    host.policy = Some(PolicyState::NoWorkspace);

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test && go test ./... && npm test && pytest -q".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };

    // Cold run: creates seeds for all 4 languages, mounts all 6 seed artifacts, deletes 4 fill kept copies.
    let first = run(&host, &req, &mut |_, _| {}).unwrap();
    assert_eq!(first.seeds.len(), 4);
    for entry in &first.seeds {
        assert!(matches!(entry.status, SeedStatus::Made { .. }), "{entry:?}");
    }
    assert_eq!(host.seed_requests.borrow().len(), 6);
    assert_eq!(host.deleted_kept.borrow().len(), 5); // 4 fill copies + 1 run copy (no changes)

    // Verify zero-config fill sessions grant only that language's registry hosts while the
    // final command session stays strictly offline (empty allow_hosts).
    let sessions = host.sessions.borrow();
    assert_eq!(sessions.len(), 5);
    assert_eq!(
        sessions[0].allow_hosts,
        vec!["index.crates.io", "static.crates.io"]
    );
    assert_eq!(
        sessions[1].allow_hosts,
        vec![
            "proxy.golang.org",
            "sum.golang.org",
            "storage.googleapis.com"
        ]
    );
    assert_eq!(sessions[2].allow_hosts, vec!["registry.npmjs.org"]);
    assert_eq!(
        sessions[3].allow_hosts,
        vec!["pypi.org", "files.pythonhosted.org"]
    );
    assert!(sessions[4].allow_hosts.is_empty());

    // Verify final session mounted all 6 seeds and exported offline defaults for every language.
    let last_session = sessions.last().unwrap().clone();
    drop(sessions);
    assert_eq!(last_session.seeds.len(), 6);
    let script = &last_session.argv[2];
    assert!(script.contains("CARGO_NET_OFFLINE=\"${CARGO_NET_OFFLINE:-true}\""));
    assert!(script.contains("GOPROXY=\"${GOPROXY:-off}\""));
    assert!(script.contains("GOSUMDB=\"${GOSUMDB:-off}\""));
    assert!(script.contains("npm_config_offline=\"${npm_config_offline:-true}\""));
    assert!(script.contains("PIP_NO_INDEX=\"${PIP_NO_INDEX:-1}\""));
    assert!(script.contains("UV_OFFLINE=\"${UV_OFFLINE:-1}\""));
    assert!(script.contains("PATH='/work/.poet-sandbox-seed/python/venv/bin':\"$PATH\""));

    // Warm run: zero fill sessions, reuses all 4 languages' seeds.
    let sessions_before = host.sessions.borrow().len();
    let second = run(&host, &req, &mut |_, _| {}).unwrap();
    assert_eq!(host.sessions.borrow().len(), sessions_before + 1);
    assert_eq!(second.seeds.len(), 4);
    for entry in &second.seeds {
        assert!(matches!(entry.status, SeedStatus::Used { .. }), "{entry:?}");
    }

    // Updating go.sum rebuilds and prunes ONLY the Go seed; Rust/Node/Python stay warm.
    host.write(
        Path::new("/repo/go.sum"),
        b"example.com/dep v1.1.0 h1:xyz=\n",
    )
    .unwrap();
    let third = run(&host, &req, &mut |_, _| {}).unwrap();
    let by_lang: BTreeMap<Language, &SeedStatus> = third
        .seeds
        .iter()
        .map(|s| (s.language, &s.status))
        .collect();
    assert!(matches!(by_lang[&Language::Rust], SeedStatus::Used { .. }));
    assert!(matches!(by_lang[&Language::Go], SeedStatus::Made { .. }));
    assert!(matches!(by_lang[&Language::Node], SeedStatus::Used { .. }));
    assert!(matches!(
        by_lang[&Language::Python],
        SeedStatus::Used { .. }
    ));
    assert_eq!(host.deleted_seeds.borrow().len(), 1);
}

#[test]
fn fill_failure_is_marked_and_skips_retrying_until_lockfile_changes() {
    let host = FakeHost::repo("/repo")
        .with_repo_files(&["go.mod", "go.sum"])
        .with_file("/repo/go.mod", "module demo\n")
        .with_file("/repo/go.sum", "dep v1 h1:1=\n");
    host.fail_fill_for
        .borrow_mut()
        .insert("poet-sandbox-seed-go".into());

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "go test ./...".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };

    let first = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        first.seeds.as_slice(),
        [e] if e.language == Language::Go && matches!(e.status, SeedStatus::FillFailed { .. })
    ));
    let after_first = host.sessions.borrow().len();
    assert_eq!(after_first, 2); // 1 failed fill + 1 cold run

    // Second run sees the failure mark and skips fill.
    let second = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        second.seeds.as_slice(),
        [e] if e.language == Language::Go && matches!(e.status, SeedStatus::FillFailed { .. })
    ));
    assert_eq!(host.sessions.borrow().len(), after_first + 1); // no fill retry
}

#[test]
fn writes_patch_receipt_condenser_output_and_structured_report() {
    let mut host = FakeHost::repo("/repo");
    host.condenser_prefix = Some("[condensed] ".into());
    *host.run_changes.borrow_mut() = (
        Counts {
            added: 1,
            changed: 1,
            deleted: 0,
        },
        BTreeSet::from(["src/lib.rs".to_string(), "tests/new.rs".to_string()]),
        Counts {
            added: 3,
            changed: 0,
            deleted: 0,
        },
    );
    *host.run_policy_line.borrow_mut() = Some(r#"hosts = ["example.org"]"#.into());

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "echo hi".into(),
        data_dir: PathBuf::from("/data"),
        condense: true,
        use_seeds: false,
        allow_hosts: vec!["crates.io".into()],
        zero_config: true,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(report.patch.is_some());
    assert_eq!(
        report.condensed.as_deref(),
        Some("[condensed] ran command\n")
    );
    let text = report_text(&report);
    assert!(text.contains("2 changes (+1 ~1 -0)"));
    assert!(text.contains("3 ignored files left out"));
    assert!(text.contains(r#"hosts = ["example.org"]"#));
    let json = report_json(&report);
    assert_eq!(json["exit_code"], json!(0));
    assert_eq!(json["changes"]["added"], json!(1));
    assert_eq!(json["ignored"]["added"], json!(3));
    assert_eq!(
        host.sessions.borrow()[0].allow_hosts,
        vec!["crates.io".to_string()]
    );
}

#[test]
fn explicit_policy_is_respected_during_seed_fill_without_extra_registry_hosts() {
    let mut host = FakeHost::repo("/repo")
        .with_repo_files(&["go.mod", "go.sum"])
        .with_file("/repo/go.mod", "module example.com/demo\ngo 1.24\n")
        .with_file("/repo/go.sum", "example.com/dep v1.0.0 h1:abc=\n");
    host.policy = Some(PolicyState::Present(PathBuf::from("/ws/policy.toml")));

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "go test ./...".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    assert_eq!(report.seeds.len(), 1);
    assert!(matches!(report.seeds[0].status, SeedStatus::Made { .. }));
    let sessions = host.sessions.borrow();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].allow_hosts.is_empty());
    assert!(sessions[1].allow_hosts.is_empty());
}

#[test]
fn leading_cd_resolves_nested_repos_absolute_paths_and_subdirectories() {
    let cfg = Config::parse("hook.toml", r#"commands = ["cargo test", "cargo clippy"]"#).unwrap();
    let host = FakeHost::repo("/parent")
        .with_policy(PolicyState::NoWorkspace)
        .with_dir("/parent", Some("/parent"))
        .with_dir("/parent/repos/spore/src", Some("/parent/repos/spore/src"))
        .with_dir("/parent/crates/sub", Some("/parent"))
        .with_dir("/tmp/not-a-repo", None)
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file(
            "/parent/repos/spore/src/Cargo.toml",
            "[package]\nname = \"spore\"\n",
        )
        .with_file(
            "/parent/repos/spore/src/Cargo.lock",
            "version = 3\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );

    // 1. Absolute host path to nested repo: resolves to nested repo root and strips `cd`.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cd /parent/repos/spore/src && cargo test && cargo clippy"
            ),
            &host
        ),
        Verdict::Claim {
            kind: "cargo test".into(),
            root: PathBuf::from("/parent/repos/spore/src"),
        }
    );

    // 2. Relative path to nested repo: resolves to nested repo root.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cd repos/spore/src && cargo test && cargo clippy"
            ),
            &host
        ),
        Verdict::Claim {
            kind: "cargo test".into(),
            root: PathBuf::from("/parent/repos/spore/src"),
        }
    );

    // 3. `cd` into a non-repo directory passes through instead of claiming against parent repo.
    assert_eq!(
        decide(
            &cfg,
            &call("/parent", "cd /tmp/not-a-repo && cargo test"),
            &host
        ),
        Verdict::Pass(Pass::NotInRepository)
    );

    // 4. `run()` executes in nested repo root (`/work`, `dir: None`), strips `cd`, and prepares
    //    seeds from the nested repo's `Cargo.lock`.
    let req = RunRequest {
        dir: PathBuf::from("/parent"),
        command: "cd /parent/repos/spore/src && cargo test && cargo clippy".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        report.seeds.as_slice(),
        [e] if e.language == Language::Rust && matches!(e.status, SeedStatus::Made { .. })
    ));
    let sessions = host.sessions.borrow();
    let run_session = sessions.last().unwrap();
    assert_eq!(run_session.root, PathBuf::from("/parent/repos/spore/src"));
    assert_eq!(run_session.dir, None);
    assert!(run_session.argv[2].ends_with("cargo test && cargo clippy"));
    assert!(!run_session.argv[2].contains("/parent/repos/spore/src"));
    drop(sessions);

    // 5. `run()` with `cd /parent/crates/sub && cargo test` (subdir of same repo) sets guest
    //    `dir = Some("/work/crates/sub")` and strips the host path.
    let sub_req = RunRequest {
        dir: PathBuf::from("/parent"),
        command: "cd /parent/crates/sub && cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: false,
        allow_hosts: vec![],
        zero_config: true,
    };
    run(&host, &sub_req, &mut |_, _| {}).unwrap();
    let sessions = host.sessions.borrow();
    let sub_session = sessions.last().unwrap();
    assert_eq!(sub_session.root, PathBuf::from("/parent"));
    assert_eq!(sub_session.dir.as_deref(), Some("/work/crates/sub"));
    assert_eq!(sub_session.argv, vec!["sh", "-c", "cargo test"]);
}

#[test]
fn rust_zero_config_fill_allows_pinned_git_https_hosts_only_during_fill() {
    let lock = r#"
version = 4

[[package]]
name = "demo"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "poet-proc"
version = "0.1.0"
source = "git+https://github.com/chrysopoet/poet-proc?tag=v0.1.0#abcdef0123456789"
"#;
    let host = FakeHost::repo("/repo")
        .with_policy(PolicyState::NoWorkspace)
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file("/repo/Cargo.lock", lock);

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };

    // Cold run: fill session gets crates.io + github.com; user command session stays offline.
    let first = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        first.seeds.as_slice(),
        [e] if e.language == Language::Rust && matches!(e.status, SeedStatus::Made { .. })
    ));
    {
        let sessions = host.sessions.borrow();
        assert_eq!(sessions.len(), 2);
        assert_eq!(
            sessions[0].allow_hosts,
            vec!["index.crates.io", "static.crates.io", "github.com"]
        );
        assert!(sessions[1].allow_hosts.is_empty());
    }

    // Warm run: zero fill sessions, user session stays offline.
    let second = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        second.seeds.as_slice(),
        [e] if e.language == Language::Rust && matches!(e.status, SeedStatus::Used { .. })
    ));
    let sessions = host.sessions.borrow();
    assert_eq!(sessions.len(), 3);
    assert!(sessions[2].allow_hosts.is_empty());
}

#[test]
fn explicit_policy_does_not_receive_auto_rust_git_hosts() {
    let lock = r#"
version = 4

[[package]]
name = "poet-proc"
version = "0.1.0"
source = "git+https://github.com/chrysopoet/poet-proc?tag=v0.1.0#abcdef0123456789"
"#;
    let mut host = FakeHost::repo("/repo")
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file("/repo/Cargo.lock", lock);
    host.policy = Some(PolicyState::Present(PathBuf::from("/ws/policy.toml")));

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        report.seeds.as_slice(),
        [e] if e.language == Language::Rust && matches!(e.status, SeedStatus::Made { .. })
    ));
    let sessions = host.sessions.borrow();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].allow_hosts.is_empty());
    assert!(sessions[1].allow_hosts.is_empty());
}

#[test]
fn guest_absent_helpers_and_wrappers_pass_through_to_host() {
    let cfg = Config::parse("hook.toml", r#"commands = ["cargo test", "cargo clippy"]"#).unwrap();
    let host = FakeHost::repo("/repo");

    for cmd in [
        "which ledgerbook && cargo test",
        "time cargo test",
        "builtin echo hi && cargo test",
        "[[ -f Cargo.toml ]] && cargo test",
        "cargo test -- --format=json | jq .",
        "shasum Cargo.lock && cargo test",
    ] {
        assert_eq!(
            decide(&cfg, &call("/repo", cmd), &host),
            Verdict::Pass(Pass::NotNamed),
            "expected Pass(NotNamed) for guest-absent helper in `{cmd}`"
        );
    }
}

#[test]
fn manifest_path_and_project_dir_flags_resolve_nested_repos_and_rewrite_for_guest() {
    let cfg = Config::parse(
        "hook.toml",
        r#"commands = ["cargo test", "cargo clippy", "go test", "npm test", "uv run"]"#,
    )
    .unwrap();
    let host = FakeHost::repo("/parent")
        .with_policy(PolicyState::NoWorkspace)
        .with_dir("/parent", Some("/parent"))
        .with_dir("/parent/repos/myrust/src", Some("/parent/repos/myrust/src"))
        .with_dir("/parent/repos/graft/src", Some("/parent/repos/graft/src"))
        .with_dir(
            "/parent/repos/graft/src/integration",
            Some("/parent/repos/graft/src"),
        )
        .with_dir("/parent/repos/mygo", Some("/parent/repos/mygo"))
        .with_dir("/parent/repos/mynode", Some("/parent/repos/mynode"))
        .with_dir("/parent/repos/mypy", Some("/parent/repos/mypy"))
        .with_dir("/tmp/not-a-repo", None)
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file(
            "/parent/repos/myrust/src/Cargo.toml",
            "[package]\nname = \"myrust\"\n",
        )
        .with_file(
            "/parent/repos/myrust/src/Cargo.lock",
            "version = 4\n[[package]]\nname = \"clap\"\nversion = \"4.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );

    // 1. Relative `--manifest-path` to nested repo root resolves to nested repo and mounts its seed.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cargo test --manifest-path repos/myrust/src/Cargo.toml --locked --offline | tail -n 10"
            ),
            &host
        ),
        Verdict::Claim {
            kind: "cargo test".into(),
            root: PathBuf::from("/parent/repos/myrust/src"),
        }
    );
    let req = RunRequest {
        dir: PathBuf::from("/parent"),
        command: "cargo test --manifest-path repos/myrust/src/Cargo.toml --locked --offline".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        report.seeds.as_slice(),
        [e] if e.language == Language::Rust && matches!(e.status, SeedStatus::Made { .. })
    ));
    let sessions = host.sessions.borrow();
    let run_session = sessions.last().unwrap();
    assert_eq!(run_session.root, PathBuf::from("/parent/repos/myrust/src"));
    assert_eq!(run_session.dir, None);
    assert!(
        run_session.argv[2]
            .ends_with("cargo test --manifest-path /work/Cargo.toml --locked --offline"),
        "unexpected guest script: {}",
        run_session.argv[2]
    );
    drop(sessions);

    // 2. Nested repo subdir + `=` form + absolute host path rewrite cleanly to `/work/...`.
    let sub_req = RunRequest {
        dir: PathBuf::from("/parent"),
        command:
            "cargo test --offline --manifest-path=/parent/repos/graft/src/integration/Cargo.toml"
                .into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: false,
        allow_hosts: vec![],
        zero_config: true,
    };
    run(&host, &sub_req, &mut |_, _| {}).unwrap();
    let sessions = host.sessions.borrow();
    let sub_session = sessions.last().unwrap();
    assert_eq!(sub_session.root, PathBuf::from("/parent/repos/graft/src"));
    assert_eq!(sub_session.dir, None);
    assert_eq!(
        sub_session.argv,
        vec![
            "sh",
            "-c",
            "cargo test --offline --manifest-path=/work/integration/Cargo.toml"
        ]
    );
    drop(sessions);

    // 3. Go `-C`, npm `--prefix`, and uv `--project` resolve to their nested repos too.
    assert_eq!(
        decide(&cfg, &call("/parent", "go test -C repos/mygo ./..."), &host),
        Verdict::Claim {
            kind: "go test".into(),
            root: PathBuf::from("/parent/repos/mygo"),
        }
    );
    assert_eq!(
        decide(
            &cfg,
            &call("/parent", "npm test --prefix repos/mynode"),
            &host
        ),
        Verdict::Claim {
            kind: "npm test".into(),
            root: PathBuf::from("/parent/repos/mynode"),
        }
    );
    assert_eq!(
        decide(
            &cfg,
            &call("/parent", "uv run --project repos/mypy pytest"),
            &host
        ),
        Verdict::Claim {
            kind: "uv run".into(),
            root: PathBuf::from("/parent/repos/mypy"),
        }
    );

    // 4. Compound command targeting two distinct nested repos passes through cleanly.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cargo test --manifest-path repos/myrust/src/Cargo.toml && cargo test --manifest-path repos/graft/src/integration/Cargo.toml"
            ),
            &host
        ),
        Verdict::Pass(Pass::MultipleRepositories)
    );

    // 5. Mixing a nested `--manifest-path` with an implicit outer-repo command passes through.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cargo test --manifest-path repos/myrust/src/Cargo.toml && cargo clippy"
            ),
            &host
        ),
        Verdict::Pass(Pass::MultipleRepositories)
    );

    // 6. `--manifest-path` pointing outside any Git repository passes through.
    assert_eq!(
        decide(
            &cfg,
            &call(
                "/parent",
                "cargo test --manifest-path /tmp/not-a-repo/Cargo.toml"
            ),
            &host
        ),
        Verdict::Pass(Pass::NotInRepository)
    );
}

#[test]
fn failed_seed_fill_surfaces_refused_hosts_policy_hint() {
    let mut host = FakeHost::repo("/repo")
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file(
            "/repo/Cargo.lock",
            "version = 4\n[[package]]\nname = \"ledgerbook\"\nversion = \"0.1.0\"\nsource = \"git+https://github.com/chrysopoet/ledgerbook?tag=v0.1.0#abcdef\"\n",
        );
    host.policy = Some(PolicyState::Present(PathBuf::from("/ws/policy.toml")));
    host.fail_fill_for
        .borrow_mut()
        .insert("poet-sandbox-seed-rust".into());
    *host.fill_policy_line.borrow_mut() =
        Some(r#"hosts = ["index.crates.io", "static.crates.io", "github.com"]"#.into());

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    let Some(SeedStatus::FillFailed { reason }) = report.seeds.first().map(|s| &s.status) else {
        panic!("expected FillFailed, got {:?}", report.seeds);
    };
    assert!(
        reason.contains(r#"hosts = ["index.crates.io", "static.crates.io", "github.com"]"#),
        "expected policy_line hint in fill failure reason, got: {reason}"
    );
}

#[test]
fn transient_sandbox_unavailable_does_not_write_failed_seed_marker() {
    let host = FakeHost::repo("/repo")
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file(
            "/repo/Cargo.lock",
            "version = 4\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );
    *host.session_error.borrow_mut() = Some(Error::SandboxFailed {
        code: Some("sandbox_unavailable".into()),
        detail: "missing hypervisor entitlement".into(),
    });

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };
    let err = run(&host, &req, &mut |_, _| {}).unwrap_err();
    assert_eq!(err.code(), "sandbox_failed");
    assert!(
        !host
            .files
            .borrow()
            .keys()
            .any(|p| p.to_string_lossy().ends_with(".failed")),
        "sandbox_unavailable must not leave a permanent .failed seed marker: {:?}",
        host.files.borrow().keys().collect::<Vec<_>>()
    );
}

#[test]
fn zero_config_subdir_and_manifest_path_propagate_detect_dirs_toolchains_and_jobs_guard() {
    let host = FakeHost::repo("/repo")
        .with_policy(PolicyState::NoWorkspace)
        .with_repo_files(&["measurements/triage/Cargo.toml"])
        .with_dir("/repo", Some("/repo"))
        .with_dir("/repo/measurements/triage", Some("/repo"));

    // 1. `--manifest-path` into a subdirectory of a root-manifestless repo.
    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test --offline --manifest-path measurements/triage/Cargo.toml".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };
    run(&host, &req, &mut |_, _| {}).unwrap();
    {
        let sessions = host.sessions.borrow();
        let s = sessions.last().unwrap();
        assert_eq!(s.root, PathBuf::from("/repo"));
        assert_eq!(
            s.detect_dirs,
            vec![PathBuf::from("/repo/measurements/triage")]
        );
        assert_eq!(s.toolchains, vec!["rust"]);
        assert!(
            s.argv[2].contains("CARGO_BUILD_JOBS") && s.argv[2].contains("/proc/meminfo"),
            "expected memory-aware CARGO_BUILD_JOBS guard in {}",
            s.argv[2]
        );
    }

    // 2. Leading `cd` into a subdirectory of the same repo.
    let cd_req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cd measurements/triage && cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: true,
    };
    run(&host, &cd_req, &mut |_, _| {}).unwrap();
    let sessions = host.sessions.borrow();
    let s = sessions.last().unwrap();
    assert_eq!(s.dir.as_deref(), Some("/work/measurements/triage"));
    assert_eq!(
        s.detect_dirs,
        vec![PathBuf::from("/repo/measurements/triage")]
    );
    assert_eq!(s.toolchains, vec!["rust"]);
}

#[test]
fn editing_policy_toml_retries_previously_failed_seed_fill() {
    let host = FakeHost::repo("/repo")
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file(
            "/repo/Cargo.lock",
            "version = 4\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        )
        .with_file("/ws/policy.toml", "memory_mib = 2048\ncpus = 4\n");
    host.fail_fill_for
        .borrow_mut()
        .insert("poet-sandbox-seed-rust".into());

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };

    // First attempt fails and caches a `.failed` marker scoped to the policy bytes.
    let first = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        first.seeds.as_slice(),
        [e] if matches!(e.status, SeedStatus::FillFailed { .. })
    ));
    let sessions_after_first = host.sessions.borrow().len();
    assert_eq!(sessions_after_first, 2);

    // Second attempt with the same policy skips retrying the fill.
    let second = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(matches!(
        second.seeds.as_slice(),
        [e] if matches!(e.status, SeedStatus::FillFailed { ref reason } if reason.contains("an earlier rust seed fill"))
    ));
    assert_eq!(host.sessions.borrow().len(), sessions_after_first + 1);

    // Editing policy.toml (e.g. uncommenting hosts) invalidates the failure marker and retries.
    host.fail_fill_for.borrow_mut().clear();
    host.files.borrow_mut().insert(
        PathBuf::from("/ws/policy.toml"),
        b"memory_mib = 4096\ncpus = 4\nhosts = [\"index.crates.io\", \"static.crates.io\"]\n"
            .to_vec(),
    );
    let third = run(&host, &req, &mut |_, _| {}).unwrap();
    assert!(
        matches!(
            third.seeds.as_slice(),
            [e] if matches!(e.status, SeedStatus::Made { .. })
        ),
        "expected retry to succeed after policy.toml changed, got {:?}",
        third.seeds
    );
}

#[test]
fn out_of_sync_cargo_lock_fill_failure_surfaces_actionable_hint() {
    let host = FakeHost::repo("/repo")
        .with_repo_files(&["Cargo.toml", "Cargo.lock"])
        .with_file("/repo/Cargo.toml", "[package]\nname = \"demo\"\n")
        .with_file(
            "/repo/Cargo.lock",
            "version = 4\n[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );
    host.fail_fill_for
        .borrow_mut()
        .insert("poet-sandbox-seed-rust".into());
    *host.fill_stderr.borrow_mut() =
        "error: cannot update the lock file /tmp/poet-sandbox-seed-rust/Cargo.lock because --locked was passed to prevent this\n".into();

    let req = RunRequest {
        dir: PathBuf::from("/repo"),
        command: "cargo test".into(),
        data_dir: PathBuf::from("/data"),
        condense: false,
        use_seeds: true,
        allow_hosts: vec![],
        zero_config: false,
    };
    let report = run(&host, &req, &mut |_, _| {}).unwrap();
    let Some(SeedStatus::FillFailed { reason }) = report.seeds.first().map(|s| &s.status) else {
        panic!("expected FillFailed, got {:?}", report.seeds);
    };
    assert!(
        reason.contains("Cargo.lock is out of sync with Cargo.toml"),
        "expected lockfile sync hint, got: {reason}"
    );
}

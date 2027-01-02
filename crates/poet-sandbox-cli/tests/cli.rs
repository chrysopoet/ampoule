//! End-to-end tests of the `ampoule` command: the real binary and real programs. Each checks the
//! exit code, the output streams, and the `--json` shape, which is validated against the schema the
//! command prints. The programs are shell scripts, so these run on Unix.

use std::fs;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
#[cfg(target_os = "macos")]
use std::time::Duration;

use serde_json::Value as Json;

fn ampoule(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn schema() -> Json {
    let output = ampoule(&["schema"]);
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).expect("schema is JSON")
}

/// Checks a JSON value against the schema of one output, as `ampoule schema` describes it.
fn assert_matches(output_name: &str, value: &Json) {
    let mut document = schema();
    let defs = document["$defs"].take();
    let mut one = document["outputs"][output_name].take();
    assert!(!one.is_null(), "no schema for output '{output_name}'");
    one["$defs"] = defs;
    let validator = jsonschema::validator_for(&one).expect("a valid schema");
    let problems: Vec<String> = validator
        .iter_errors(value)
        .map(|e| e.to_string())
        .collect();
    assert!(
        problems.is_empty(),
        "{output_name} does not match its schema: {problems:?}\n{value:#}"
    );
}

/// The JSON error on standard error, checked against its schema, and its code.
/// Removes the receipt key a command run with `home` kept in the Keychain, with
/// `security`, which removes an item another program made without asking, and is given the item's
/// names only, never its value.
#[cfg(target_os = "macos")]
fn forget_receipt_key(home: &Path) {
    let account = poet_sandbox_data::Locations::at(home.to_path_buf(), home.to_path_buf())
        .receipt_key_account()
        .unwrap();
    let _ = Command::new("security")
        .args([
            "delete-generic-password",
            "-s",
            poet_sandbox_secrets::SERVICE,
            "-a",
        ])
        .arg(&account)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn json_error(output: &Output, exit: i32) -> String {
    assert_eq!(output.status.code(), Some(exit), "{}", stderr(output));
    assert!(
        output.stdout.is_empty(),
        "an error prints nothing on standard output"
    );
    let value: Json = serde_json::from_str(stderr(output).trim()).expect("a JSON error");
    assert_matches("error", &value);
    value["error"]["code"].as_str().unwrap().to_string()
}

/// `ampoule toolchain lock`. Building a pack needs the install world, a guest and the network, so it
/// is checked in `ampoule-potion`'s and the consumer's tests with potion's fake world, and with the
/// real VM below; here the command's shape and its refusals, which build nothing.
mod toolchain {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_pack_that_cannot_be_named_is_refused_before_anything_is_built() {
        let dir = tempfile::tempdir().unwrap();
        let policy = dir.path().join("ampoule.toml");
        let policy_arg = policy.to_str().unwrap();
        // Not KIND@VERSION.
        let output = ampoule(&["--json", "toolchain", "lock", "--policy", policy_arg, "go"]);
        assert_eq!(json_error(&output, 2), "toolchain_unknown");
        // A kind potion has no installer of.
        let output = ampoule(&[
            "--json",
            "toolchain",
            "lock",
            "--policy",
            policy_arg,
            "nothing@1.0",
        ]);
        assert_eq!(json_error(&output, 2), "toolchain_unknown");
        // Not an exact version.
        let output = ampoule(&[
            "--json",
            "toolchain",
            "lock",
            "--policy",
            policy_arg,
            "node@26",
        ]);
        assert_eq!(json_error(&output, 2), "toolchain_unknown");
        assert!(!dir.path().join("ampoule.lock").exists());
    }

    /// A lock that is not potion's is refused, and left as it was.
    #[cfg(unix)]
    #[test]
    fn a_lock_that_cannot_be_read_is_refused_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let policy = dir.path().join("ampoule.toml");
        let lock = dir.path().join("ampoule.lock");
        fs::write(&lock, "not = [toml").unwrap();
        let output = ampoule(&[
            "--json",
            "toolchain",
            "lock",
            "--policy",
            policy.to_str().unwrap(),
            "node@26.14.0",
        ]);
        assert_eq!(json_error(&output, 2), "toolchain_lock_invalid");
        assert_eq!(fs::read_to_string(&lock).unwrap(), "not = [toml");
    }

    #[cfg(unix)]
    #[test]
    fn the_arguments_are_required() {
        // Without --policy, the workspace's policy: a home with no workspace has none.
        let home = tempfile::tempdir().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["--json", "toolchain", "lock", "go@1.27.4"])
            .env("HOME", home.path())
            .current_dir(home.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(json_error(&output, 2), "no_workspace");
        let output = ampoule(&["--json", "toolchain", "lock", "--policy", "p.toml"]);
        assert_eq!(json_error(&output, 2), "usage");
    }

    #[test]
    fn the_lock_file_and_the_answer_are_in_the_schema() {
        let document = schema();
        assert!(!document["outputs"]["toolchain_lock"].is_null());
        assert!(!document["input"]["toolchain_lock_file"].is_null());
        let help = ampoule(&["toolchain", "lock", "--help"]);
        let text = String::from_utf8_lossy(&help.stdout).into_owned();
        assert!(text.contains("toolchain_lock"), "{text}");
        assert!(text.contains("lock"), "{text}");
    }
}

#[test]
fn a_wrong_time_limit_is_a_usage_error_in_json_too() {
    let output = ampoule(&[
        "--json",
        "vm",
        "run",
        "--workspace",
        ".",
        "--timeout",
        "10",
        "--",
        "x",
    ]);
    assert_eq!(json_error(&output, 2), "usage");
    let text = ampoule(&[
        "vm",
        "run",
        "--workspace",
        ".",
        "--timeout",
        "10",
        "--",
        "x",
    ]);
    assert_eq!(text.status.code(), Some(2));
    assert!(
        stderr(&text).starts_with("poet-sandbox: "),
        "{}",
        stderr(&text)
    );
}

#[test]
fn readiness_never_registers_installs_or_echoes_policy() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    let check = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .current_dir(&project)
            .args(["--json", "ready"])
            .args(args)
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(!stdout(&out).contains("private-value"));
        let doc: Json = serde_json::from_slice(&out.stdout).unwrap();
        assert_matches("ready", &doc);
        doc
    };
    let fresh = check(&["vm"]);
    assert_eq!(fresh["ready"], false);
    assert!(fresh["workspace"].is_null());
    assert!(check(&["native"])["packs"].is_null());
    assert!(!dir.path().join(".chrysopoet").exists());
    let home = dir.path().canonicalize().unwrap();
    let locations = poet_sandbox_data::Locations::at(home.clone(), home.clone());
    let (ws, _) = locations.locate_or_create_workspace(&project).unwrap();
    let partial = check(&["vm"]);
    assert_eq!(partial["workspace"], ws.name.as_str());
    assert_eq!(partial["ready"], false);
    assert!(!locations
        .policy_location(&ws)
        .unwrap()
        .parent()
        .unwrap()
        .exists());
    fs::write(project.join("bad.toml"), "private-value = [").unwrap();
    let invalid = check(&["vm", "--policy", "bad.toml"]);
    assert_eq!(invalid["ready"], false);
    assert!(!locations.toolchains_dir().exists());
}

#[test]
fn a_native_run_without_a_program_is_a_usage_error() {
    let output = ampoule(&["--json", "native", "run", "--folder", "tools"]);
    assert_eq!(json_error(&output, 2), "usage");
}

#[test]
fn help_and_version_go_to_standard_output() {
    let help = ampoule(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("Start here:"));
    let version = ampoule(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("poet-sandbox "));
}

#[test]
fn the_schema_lists_every_error_code_and_matches_its_snapshot() {
    let document = schema();
    let snapshot = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots/schema.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&document).unwrap());
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        fs::write(&snapshot, &text).unwrap();
    }
    let stored = fs::read_to_string(&snapshot)
        .expect("a stored snapshot; run with UPDATE_SNAPSHOTS=1 to write it");
    assert_eq!(
        text, stored,
        "the schema changed; if intended, run with UPDATE_SNAPSHOTS=1"
    );
    for output in ["vm_run", "native_run", "error"] {
        assert!(
            !document["outputs"][output].is_null(),
            "no schema for {output}"
        );
    }
    let codes = document["$defs"]["error"]["properties"]["error"]["properties"]["code"]["enum"]
        .as_array()
        .unwrap()
        .len();
    // Seven of the command's own, then the sandbox's (among them the two of a
    // grant's image, `socket_path_too_long`, `change_moved`, `kept_copy_busy` and
    // `kept_copy_unknown`, the patch's and the branch's four, `runner_refused` and
    // `runner_mismatch`, `tier_unsupported` of a machine's tier, and the session tree's
    // `fork_unknown`, `fork_stale` and `fork_budget_exceeded`, and `workspace_too_large` of a
    // folder a world cannot hold, the seeds' four: `seed_not_found`, `seed_changed`,
    // `seed_path_shown` and `seed_source_missing`, and the checkpoints' two: `checkpoint_invalid`
    // and `checkpoint_unknown`), the locations' two, the receipt's seven (four of its boundary
    // log), the secret store's two, the toolchains' eight, `policy_exists`, and `ampoule-hook`'s
    // six unique codes (`config_invalid`, `hook_input_invalid`, `no_policy`,
    // `ampoule_unavailable`, `sandbox_failed`, `io`).
    // The sandbox's and the toolchains' `interrupted` is the command's, listed once.
    assert_eq!(codes, 65);
}

/// `ampoule vm run`. The refusals need no machine; the real run is opt-in below.
mod vm {
    use super::*;

    #[cfg(target_os = "macos")]
    mod build_seeds;
    #[cfg(target_os = "macos")]
    mod idle;
    #[cfg(target_os = "macos")]
    mod target_receipts;

    #[cfg(unix)]
    /// A home of the test's own, with a repository `project` that has a `src` folder, a policy, and
    /// a copy of the command with no runner beside it, so a run stops after its workspace is found
    /// or made.
    struct FirstUse {
        _scratch: tempfile::TempDir,
        home: std::path::PathBuf,
        project: std::path::PathBuf,
        policy: std::path::PathBuf,
        ampoule: std::path::PathBuf,
    }

    /// How a run with no runner beside the command stops: `sandbox_unavailable` where the VM
    /// sandbox is offered, `sandbox_unsupported` elsewhere; and its exit code.
    #[cfg(unix)]
    fn no_runner() -> (&'static str, i32) {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            ("sandbox_unavailable", 1)
        } else {
            ("sandbox_unsupported", 2)
        }
    }

    #[cfg(unix)]
    fn first_use() -> FirstUse {
        let scratch = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(scratch.path()).unwrap();
        let project = home.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join("src")).unwrap();
        let policy = home.join("policy.toml");
        fs::write(&policy, "memory_mib = 512\ncpus = 2\n").unwrap();
        fs::create_dir_all(home.join("bin")).unwrap();
        let ampoule = home.join("bin/ampoule");
        fs::copy(env!("CARGO_BIN_EXE_poet-sandbox"), &ampoule).unwrap();
        FirstUse {
            _scratch: scratch,
            home,
            project,
            policy,
            ampoule,
        }
    }

    /// Starts the copy of the binary that `first_use` made. On Linux a copy just written can be
    /// busy for a moment, while a process another test forked still holds the copy's handle until
    /// it runs its own program, so a start refused as busy is tried again.
    #[cfg(unix)]
    fn spawn_copy(command: &mut Command) -> std::process::Child {
        for _ in 0..100 {
            match command.spawn() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                started => return started.unwrap(),
            }
        }
        panic!("the copy of the binary stayed busy")
    }

    /// With no policy, `vm session`, and `vm run` on a terminal, take the default policy, and
    /// standard error says so.
    #[cfg(unix)]
    #[test]
    fn with_no_policy_the_default_is_said_and_taken() {
        let place = first_use();
        let project = place.project.to_str().unwrap();
        let cases: [(&[&str], bool); 2] = [
            (
                &["--json", "vm", "session", "--init", "--workspace", project],
                false,
            ),
            (
                &[
                    "--json",
                    "vm",
                    "run",
                    "--init",
                    "--workspace",
                    project,
                    "--",
                    "true",
                ],
                true,
            ),
        ];
        for (args, terminal) in cases {
            let mut command = Command::new(&place.ampoule);
            command
                .args(args)
                .env("HOME", &place.home)
                .env_remove("POET_SANDBOX_ASSUME_TERMINAL")
                .stdin(Stdio::null());
            if terminal {
                command.env("POET_SANDBOX_ASSUME_TERMINAL", "1");
            }
            let output = spawn_copy(command.stdout(Stdio::piped()).stderr(Stdio::piped()))
                .wait_with_output()
                .unwrap();
            let err = stderr(&output);
            assert!(
                err.contains("no policy given: the default"),
                "{args:?}: {err}"
            );
            let error: Json = serde_json::from_str(err.lines().last().unwrap()).unwrap();
            assert_eq!(error["error"]["code"], no_runner().0, "{args:?}");
        }
    }

    /// `vm shell` needs a terminal; with none it refuses, and names `vm session`.
    #[cfg(unix)]
    #[test]
    fn a_shell_with_no_terminal_is_refused_and_names_vm_session() {
        let place = first_use();
        let output = spawn_copy(
            Command::new(&place.ampoule)
                .args(["--json", "vm", "shell", "--workspace"])
                .arg(&place.project)
                .env("HOME", &place.home)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
        )
        .wait_with_output()
        .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_eq!(error["error"]["code"], "usage");
        assert!(error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("vm session"));
    }

    #[cfg(unix)]
    impl FirstUse {
        /// `vm run` from `dir`, with the test's home; `answers` makes it a terminal fed by a pipe.
        fn run(&self, dir: &Path, extra: &[&str], answers: Option<&str>) -> Output {
            let mut args = vec!["--json", "vm", "run", "--workspace", dir.to_str().unwrap()];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["--", "true"]);
            let mut command = Command::new(&self.ampoule);
            command
                .args(&args)
                .env("HOME", &self.home)
                .env_remove("POET_SANDBOX_ASSUME_TERMINAL")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            match answers {
                Some(_) => {
                    command
                        .env("POET_SANDBOX_ASSUME_TERMINAL", "1")
                        .stdin(Stdio::piped());
                }
                None => {
                    command.stdin(Stdio::null());
                }
            }
            let mut child = spawn_copy(&mut command);
            if let Some(text) = answers {
                use std::io::Write;
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
            }
            child.wait_with_output().unwrap()
        }

        fn policy(&self) -> &str {
            self.policy.to_str().unwrap()
        }

        fn workspaces(&self) -> Vec<poet_workspace::Workspace> {
            use poet_workspace::Registry;
            poet_workspace_fs::FsRegistry::for_home(&self.home)
                .list()
                .unwrap()
        }
    }

    #[cfg(unix)]
    /// The code of the JSON error on the last line of standard error, after any notice or question
    /// before it.
    fn last_error(output: &Output, exit: i32) -> String {
        assert_eq!(output.status.code(), Some(exit), "{}", stderr(output));
        assert!(
            output.stdout.is_empty(),
            "an error prints nothing on standard output"
        );
        let text = stderr(output);
        let line = text.lines().last().unwrap_or("");
        let value: Json =
            serde_json::from_str(&line[line.find('{').unwrap_or(0)..]).expect("a JSON error");
        assert_matches("error", &value);
        value["error"]["code"].as_str().unwrap().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_outside_any_workspace_is_refused_as_no_workspace() {
        let first = first_use();
        let output = first.run(&first.project, &["--policy", first.policy()], None);
        assert_eq!(json_error(&output, 2), "no_workspace");
        let text = stderr(&output);
        assert!(
            text.contains("--init") && text.contains("poet-workspace init"),
            "{text}"
        );
        assert!(first.workspaces().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn init_makes_the_proposed_workspace_and_says_so() {
        let first = first_use();
        let src = first.project.join("src");
        let output = first.run(&src, &["--init", "--policy", first.policy()], None);
        // No runner is beside the command, so the run stops after its workspace is made.
        let (code, exit) = no_runner();
        assert_eq!(last_error(&output, exit), code);
        let made = first.workspaces();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].dir, first.project, "the repository root");
        assert!(
            stderr(&output).contains(&format!(
                "poet-sandbox: created workspace 'project' for {}",
                first.project.display()
            )),
            "{}",
            stderr(&output)
        );
        let again = first.run(&src, &["--init", "--policy", first.policy()], None);
        assert!(!stderr(&again).contains("created workspace"));
        assert_eq!(first.workspaces().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn on_a_terminal_workrooms_questions_are_asked_and_the_answer_is_made() {
        let first = first_use();
        let src = first.project.join("src");
        let output = first.run(&src, &["--policy", first.policy()], Some(".\nmine\n"));
        let (code, exit) = no_runner();
        assert_eq!(last_error(&output, exit), code);
        let text = stderr(&output);
        assert!(text.contains("Main directory ["), "{text}");
        assert!(text.contains("Workspace name [src]: "), "{text}");
        let made = first.workspaces();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].dir, src);
        assert_eq!(made[0].name.as_str(), "mine");
    }

    #[cfg(unix)]
    #[test]
    fn a_policy_that_is_not_valid_makes_no_workspace() {
        let first = first_use();
        fs::write(&first.policy, "not toml =").unwrap();
        let output = first.run(
            &first.project,
            &["--init", "--policy", first.policy()],
            None,
        );
        assert_eq!(json_error(&output, 2), "policy_invalid");
        assert!(first.workspaces().is_empty());
    }

    #[test]
    fn a_run_without_its_workspace_is_a_usage_error_in_json() {
        let output = ampoule(&["--json", "vm", "run", "--", "true"]);
        assert_eq!(json_error(&output, 2), "usage");
    }

    #[test]
    fn the_vm_run_output_schema_is_part_of_the_document() {
        let document = schema();
        assert!(document["outputs"]["vm_run"].is_object());
        assert!(document["input"]["vm_run_policy"].is_object());
        let codes = document["$defs"]["error"]["properties"]["error"]["properties"]["code"]["enum"]
            .as_array()
            .unwrap();
        assert!(codes.iter().any(|code| code == "secret_missing"));
        assert!(codes.iter().any(|code| code == "no_workspace"));
    }

    /// A project, a workspace for it, a world's root and a policy, on a home folder of the test's
    /// own. The command runs with that home (`HOME`), so it finds the workspace and the root there.
    #[cfg(target_os = "macos")]
    struct Real {
        _scratch: tempfile::TempDir,
        home: PathBuf,
        project: PathBuf,
        policy: PathBuf,
    }

    #[cfg(target_os = "macos")]
    fn real() -> Real {
        real_with(Root::Userland)
    }

    /// What a [`Real`] home holds for a world's root.
    #[cfg(target_os = "macos")]
    enum Root {
        /// potion's userland pack and its lock, `root.lock`, cloned from the packs' folder
        /// `POET_SANDBOX_TEST_TOOLCHAINS`, which an earlier run filled.
        Userland,
        /// A fresh machine: no pack.
        Nothing,
    }

    #[cfg(target_os = "macos")]
    fn real_with(root: Root) -> Real {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(scratch.path()).unwrap();
        let project = home.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::write(project.join("notes.txt"), "before").unwrap();
        // The workspace of the project, made with poet-workspace's own library.
        let workspaces = poet_workspace::Workspaces::new(
            poet_workspace_fs::FsRegistry::for_home(&home),
            poet_workspace_fs::FsDirectories,
            home.clone(),
        );
        workspaces.create("anvil", &project, false).unwrap();
        if let Root::Userland = root {
            let source = PathBuf::from(
                std::env::var("POET_SANDBOX_TEST_TOOLCHAINS")
                    .expect("POET_SANDBOX_TEST_TOOLCHAINS"),
            );
            let lock = fs::read_to_string(source.join(poet_sandbox_vm::ROOT_LOCK)).unwrap();
            let pack = lock
                .lines()
                .find_map(|line| line.strip_prefix("digest = \""))
                .and_then(|rest| rest.strip_suffix('"'))
                .expect("the root lock names its pack")
                .to_string();
            let into = home.join(".chrysopoet/poet-sandbox/toolchains");
            fs::create_dir_all(&into).unwrap();
            fs::write(into.join(poet_sandbox_vm::ROOT_LOCK), &lock).unwrap();
            let cloned = Command::new("cp")
                .args(["-c", "-R", "-p"])
                .arg(source.join(&pack))
                .arg(into.join(&pack))
                .status()
                .unwrap();
            assert!(cloned.success());
        }
        // The runner beside the binary, signed with the hypervisor entitlement, as it needs.
        // Signed once for all the tests: a test that signs it while another starts it makes that
        // one fail.
        static SIGNED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let signed = *SIGNED.get_or_init(|| {
            let runner = Path::new(env!("CARGO_BIN_EXE_poet-sandbox"))
                .with_file_name("poet-sandbox-vm-runner");
            let entitlements = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../poet-sandbox-engine/hypervisor.entitlements");
            Command::new("codesign")
                .args(["-s", "-", "-f", "--entitlements"])
                .arg(&entitlements)
                .arg(&runner)
                .status()
                .unwrap()
                .success()
        });
        assert!(signed, "the runner must be built: cargo build --workspace");
        let policy = home.join("policy.toml");
        fs::write(&policy, "memory_mib = 512\ncpus = 2\n").unwrap();
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        Real {
            _scratch: scratch,
            home,
            project,
            policy,
        }
    }

    /// A run signs its receipt with a key the command keeps in the Keychain for this home: removed
    /// when the test ends, so no test leaves an item behind.
    #[cfg(target_os = "macos")]
    impl Drop for Real {
        fn drop(&mut self) {
            crate::forget_receipt_key(&self.home);
        }
    }

    #[cfg(target_os = "macos")]
    impl Real {
        /// The folder of the userland pack, the world's root, as `root.lock` names it.
        fn root_pack(&self) -> PathBuf {
            let toolchains = self.home.join(".chrysopoet/poet-sandbox/toolchains");
            let lock = fs::read_to_string(toolchains.join(poet_sandbox_vm::ROOT_LOCK)).unwrap();
            let pack = lock
                .lines()
                .find_map(|line| line.strip_prefix("digest = \""))
                .and_then(|rest| rest.strip_suffix('"'))
                .expect("the root lock names its pack");
            toolchains.join(pack)
        }

        /// The SHA-256 of the root image, the first line of its stamp.
        fn root_digest(&self) -> String {
            let stamp = fs::read_to_string(self.root_pack().join("pack.img.sha256")).unwrap();
            stamp.lines().next().unwrap().to_string()
        }

        /// The command, as a process, with the test's home and policy and the given tail.
        fn command(&self, extra: &[&str], program: &[&str]) -> Command {
            let mut args = vec![
                "--json",
                "vm",
                "run",
                "--workspace",
                self.project.to_str().unwrap(),
                "--policy",
                self.policy.to_str().unwrap(),
            ];
            args.extend_from_slice(extra);
            args.push("--");
            args.extend_from_slice(program);
            let mut command = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"));
            command
                .args(&args)
                .env("HOME", &self.home)
                .stdin(Stdio::null());
            command
        }
    }

    /// A real run through the command, on a Mac with Apple silicon, with the runner beside the
    /// binary and potion's userland pack, the world's root, in the packs' folder
    /// `POET_SANDBOX_TEST_TOOLCHAINS`.
    ///
    /// ```sh
    /// cargo build --workspace
    /// POET_SANDBOX_TEST_TOOLCHAINS=~/.chrysopoet/ampoule/toolchains cargo test -p ampoule-cli -- --ignored --test-threads 1
    /// ```
    ///
    #[cfg(all(target_os = "macos", feature = "start-profile"))]
    #[test]
    #[ignore = "release phase profile for Ledgerbook, one signed runner at a time"]
    fn start_profile() {
        let warm = match std::env::var("START_MODE").unwrap().as_str() {
            "first" => false,
            "warm" => true,
            _ => panic!("unknown start mode"),
        };
        let real = real();
        if warm {
            assert!(real
                .command(&[], &["true"])
                .output()
                .unwrap()
                .status
                .success());
        }
        let mut command = real.command(&[], &["true"]);
        command.env("POET_SANDBOX_START_PROFILE", "1");
        let before = std::time::Instant::now();
        let output = command.output().unwrap();
        let total = before.elapsed().as_nanos();
        assert!(output.status.success(), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("vm_run", &value);
        assert_eq!(value["applied"], Json::Bool(false));
        let log = stderr(&output);
        let row = log.lines().find_map(|s| s.strip_prefix("PHASES ")).unwrap();
        let times: [u128; 12] = serde_json::from_str(row).unwrap();
        assert_eq!(times[0], 0);
        let mut data = Json::Object(Default::default());
        for (pair, name) in times.windows(2).zip([
            "cli",
            "setup",
            "policy",
            "prepare",
            "before_boot",
            "boot",
            "after_boot",
            "exec",
            "finish",
            "receipt",
            "cleanup",
        ]) {
            let elapsed = pair[1].checked_sub(pair[0]).unwrap();
            data[name] = Json::from(u64::try_from(elapsed).unwrap());
        }
        data["outside"] = Json::from(u64::try_from(total.checked_sub(times[11]).unwrap()).unwrap());
        data["total"] = Json::from(u64::try_from(total).unwrap());
        println!("PROFILE {data}");
    }

    /// One thread: each test signs the runner, and two signings of one file at once fail.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_run_writes_its_copy_and_the_json_matches_its_schema() {
        let real = real();
        let script = [
            "sh",
            "-c",
            "echo added > /work/added.txt; echo changed > /work/notes.txt",
        ];
        let output = real.command(&[], &script).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        // The world held at least the guest's kernel and agent.
        let usage = &value["usage"];
        let held = usage["peak_footprint_bytes"]
            .as_u64()
            .or(usage["peak_memory_bytes"].as_u64());
        assert!(held.unwrap_or(0) > 16 << 20, "{usage}");
        assert_eq!(value["applied"], Json::Bool(false));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
        // Its signature verifies, with this user's key.
        let mut verify = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["--json", "receipt", "verify"])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            verify
                .stdin
                .take()
                .unwrap()
                .write_all(&output.stdout)
                .unwrap();
        }
        let verified = verify.wait_with_output().unwrap();
        assert_eq!(verified.status.code(), Some(0));
        let verified: Json = serde_json::from_slice(&verified.stdout).unwrap();
        assert_eq!(verified["this_users_key"], true);

        let output = real.command(&["--apply"], &script).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        assert_eq!(value["applied"], Json::Bool(true));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "changed\n"
        );
        assert!(real.project.join("added.txt").exists());
    }

    /// A world roots in potion's userland pack, with no guest image on the machine (ADR kk9u):
    /// `sh`, `git` and the userland's C toolchain run, a program it builds runs,
    /// the receipt names the pack's image, and the copy's changes come back.
    #[test]
    #[ignore = "needs the userland pack (POET_SANDBOX_TEST_TOOLCHAINS) and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_world_runs_sh_git_and_a_toolchain_with_no_guest_image() {
        let real = real();
        let script = "cd /work && git init -q && git -c user.email=a@b -c user.name=a commit -q \
                      --allow-empty -m first && git log --format=%s && \
                      printf 'int main(void){return 7;}' > m.c && cc -o m m.c; ./m; echo built $?";
        let output = real.command(&[], &["sh", "-c", script]).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        assert_eq!(
            value["outcome"]["stdout"], "first\nbuilt 7\n",
            "{}",
            value["outcome"]
        );
        let build = value["receipt"]["checks"]["build"].as_str().unwrap();
        assert!(build.starts_with("poet-sandbox-engine "), "{build}");
        let lock = real
            .home
            .join(".chrysopoet/poet-sandbox/toolchains/root.lock");
        let pack = fs::read_to_string(lock).unwrap();
        let pack = pack
            .lines()
            .find_map(|line| line.strip_prefix("digest = \""))
            .unwrap()
            .trim_end_matches('"')
            .to_string();
        let stamp = real
            .home
            .join(".chrysopoet/poet-sandbox/toolchains")
            .join(pack)
            .join("pack.img.sha256");
        let stamp = fs::read_to_string(stamp).unwrap();
        let image_digest = value["receipt"]["image_digest"].as_str().unwrap();
        assert!(stamp.contains(image_digest), "{image_digest} in {stamp}");
        let added = value["changeset"]["added"].as_array().unwrap();
        assert!(
            added.iter().any(|entry| entry["path"] == "m.c"),
            "{added:?}"
        );
        assert!(
            !real.home.join(".chrysopoet/poet-sandbox/images").exists(),
            "no guest image was fetched"
        );
    }

    /// A fresh machine, with no pack (ADR kk9u): the first run writes potion's bootstrap root,
    /// installs the userland pack in a world rooted in it, and
    /// roots its own world in that pack; the policy's Rust, Node, Go and Python packs install in
    /// worlds rooted in the userland and run as shared images: a Rust project builds and runs, and
    /// its files come back in the changeset. Needs the network.
    #[test]
    #[ignore = "needs the hypervisor entitlement and the network"]
    #[cfg(target_os = "macos")]
    fn a_fresh_machine_builds_every_pack_with_no_guest_image_and_a_rust_project_builds() {
        use std::os::unix::fs::PermissionsExt;
        let real = real_with(Root::Nothing);
        let policy = real.home.join("packs.toml");
        let text = fs::read_to_string(&real.policy).unwrap();
        fs::write(
            &policy,
            format!(
                "toolchains = [\"rust@1.100.1\", \"node@26.14.0\", \"go@1.27.4\", \
                 \"python@3.13.18\"]\n{text}"
            ),
        )
        .unwrap();
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        let script = "node --version && go version && python3 --version && cd /work && \
                      cargo init -q --vcs none --name hello hello && cd hello && \
                      cargo build -q && ./target/debug/hello";
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["--json", "vm", "run", "--workspace"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&policy)
            .args(["--", "sh", "-c", script])
            .env("HOME", &real.home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        let stdout = value["outcome"]["stdout"].as_str().unwrap();
        for want in ["v26.14.0", "go1.27.4", "Python 3.13.18", "Hello, world!"] {
            assert!(stdout.contains(want), "{want} in {stdout}");
        }
        let build = value["receipt"]["checks"]["build"].as_str().unwrap();
        assert!(build.starts_with("poet-sandbox-engine "), "{build}");
        let added = value["changeset"]["added"].as_array().unwrap();
        assert!(
            added
                .iter()
                .any(|entry| entry["path"] == "hello/Cargo.toml"),
            "{added:?}"
        );
        let toolchains = real.home.join(".chrysopoet/poet-sandbox/toolchains");
        assert!(
            toolchains.join(poet_sandbox_vm::ROOT_LOCK).is_file(),
            "the userland pack is kept and locked"
        );
        assert!(
            !real.home.join(".chrysopoet/poet-sandbox/images").exists(),
            "no guest image was fetched"
        );
    }

    /// A real run with no host runs, its copy is applied with `--apply`, and a policy with a host
    /// runs too: its relay is a link of belljar's boundary.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn guide_results_and_readiness_in_a_disposable_project() {
        use std::io::Write;
        let real = real();
        let readiness = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &real.home)
            .args(["--json", "ready", "vm", "--dir"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&real.policy)
            .output()
            .unwrap();
        let checked: Json = serde_json::from_slice(&readiness.stdout).unwrap();
        assert_matches("ready", &checked);
        assert_eq!(checked["ready"], true, "{checked}");
        for (program, code) in [(vec!["true"], 0), (vec!["sh", "-c", "exit 7"], 7)] {
            let out = real.command(&[], &program).output().unwrap();
            assert!(out.status.success(), "{}", stderr(&out));
            let doc: Json = serde_json::from_slice(&out.stdout).unwrap();
            assert_matches("vm_run", &doc);
            assert_eq!(doc["outcome"]["exit"]["code"], code);
            assert_eq!(doc["applied"], false);
        }
        let mut session = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &real.home)
            .args(["vm", "session", "--keep", "--workspace"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&real.policy)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        session
            .stdin
            .take()
            .unwrap()
            .write_all(b"{\"argv\":[\"sh\",\"-c\",\"echo reviewed > /work/review.txt\"]}\n")
            .unwrap();
        let output = session.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        let mut last = Json::Null;
        for line in stdout(&output).lines() {
            last = serde_json::from_str(line).unwrap();
            assert_matches("vm_session_event", &last);
        }
        let id = last["kept"].as_str().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &real.home)
            .args(["--json", "kept", "apply", id, "review.txt", "--dry-run"])
            .output()
            .unwrap();
        assert_matches(
            "kept_preview",
            &serde_json::from_slice(&out.stdout).unwrap(),
        );
        assert!(!real.project.join("review.txt").exists());
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    fn a_real_run_runs_with_or_without_a_host() {
        let real = real();
        let script = [
            "sh",
            "-c",
            "echo added > /work/added.txt; echo changed > /work/notes.txt",
        ];
        let output = real.command(&[], &script).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        let build = value["receipt"]["checks"]["build"].as_str().unwrap();
        assert!(build.starts_with("poet-sandbox-engine "), "{build}");
        assert_eq!(value["receipt"]["hosts"], serde_json::json!([]));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
        let output = real.command(&["--apply"], &script).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "changed\n"
        );
        assert!(real.project.join("added.txt").exists());
        // A host runs too.
        let with_host = real.home.join("host.toml");
        let policy = fs::read_to_string(&real.policy).unwrap();
        fs::write(&with_host, format!("{policy}hosts = [\"example.com\"]\n")).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["--json", "vm", "run", "--workspace"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&with_host)
            .args(["--", "true"])
            .env("HOME", &real.home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        let build = value["receipt"]["checks"]["build"].as_str().unwrap();
        assert!(build.starts_with("poet-sandbox-engine "), "{build}");
    }

    /// A real sandbox session through the command: the second command sees the first's
    /// file, a line that is not a command is refused and the session goes on, every event matches
    /// its schema, and the finished event's receipt lists every command and verifies.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_sandbox_session_runs_commands_over_one_copy() {
        let real = real();
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                real.policy.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut input = child.stdin.take().unwrap();
            for line in [
                r#"{"argv":["sh","-c","echo one > /work/made.txt"]}"#,
                r#"{"argv": "not a list"}"#,
                r#"{"argv":["cat","/work/made.txt"]}"#,
                r#"{"argv":["sleep","30"],"timeout_ms":300}"#,
                r#"{"argv":["sh","-c","echo two >&2; exit 4"]}"#,
            ] {
                writeln!(input, "{line}").unwrap();
            }
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let events: Vec<Json> = String::from_utf8(output.stdout.clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
            .collect();
        for event in &events {
            assert_matches("vm_session_event", event);
        }
        let of =
            |kind: &str| -> Vec<&Json> { events.iter().filter(|e| e["event"] == kind).collect() };
        assert_eq!(of("refused").len(), 1);
        assert_eq!(of("refused")[0]["line"], 2);
        let output_of = |command: u64| -> String {
            of("output")
                .iter()
                .filter(|e| e["command"] == command)
                .map(|e| e["text"].as_str().unwrap())
                .collect()
        };
        assert_eq!(
            output_of(1),
            "one\n",
            "the second command saw the first's file"
        );
        assert_eq!(output_of(3), "two\n");
        let exits: Vec<Json> = of("exited").iter().map(|e| e["exit"].clone()).collect();
        assert_eq!(
            exits,
            [
                serde_json::json!({"code": 0}),
                serde_json::json!({"code": 0}),
                serde_json::json!({"timed_out": true}),
                serde_json::json!({"code": 4}),
            ]
        );
        let finished = events.last().unwrap();
        assert_eq!(finished["event"], "finished");
        assert_eq!(
            finished["changeset"]["added"],
            serde_json::json!([{"path": "made.txt", "kind": "file"}])
        );
        assert_eq!(finished["receipt"]["commands"].as_array().unwrap().len(), 4);
        assert!(
            !real.project.join("made.txt").exists(),
            "applied without --apply"
        );
        let mut verify = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["--json", "receipt", "verify"])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            verify
                .stdin
                .take()
                .unwrap()
                .write_all(finished.to_string().as_bytes())
                .unwrap();
        }
        assert_eq!(verify.wait_with_output().unwrap().status.code(), Some(0));
    }

    /// A sandbox session with no policy runs over the userland pack, with no host.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_sandbox_session_with_no_policy_runs_over_the_userland_pack() {
        let real = real();
        let base = real.root_digest();
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--workspace",
                real.project.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            writeln!(child.stdin.take().unwrap(), r#"{{"argv":["true"]}}"#).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let last: Json = serde_json::from_str(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .last()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(last["event"], "finished");
        assert_eq!(last["receipt"]["image_digest"], base.as_str());
        assert_eq!(last["receipt"]["hosts"], serde_json::json!([]));
    }

    /// A request to a host the policy does not allow is refused with the line that allows it, in
    /// the guest and in the command's events; with that line in the policy, the next session
    /// reaches the host's relay.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_denied_host_names_the_policy_line_that_allows_it() {
        let real = real();
        let session = |policy: &Path| -> Vec<Json> {
            let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
                .args([
                    "vm",
                    "session",
                    "--workspace",
                    real.project.to_str().unwrap(),
                    "--policy",
                    policy.to_str().unwrap(),
                ])
                .env("HOME", &real.home)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            {
                use std::io::Write;
                writeln!(
                    child.stdin.take().unwrap(),
                    r#"{{"argv":["sh","-c","wget -q -O - http://denied.test/ 2>&1; wget -q -S -O /dev/null http://denied.test/ 2>&1 | head -1; true"],"timeout_ms":20000}}"#
                )
                .unwrap();
            }
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        };
        let events = session(&real.policy);
        let exited = events.iter().find(|e| e["event"] == "exited").unwrap();
        assert_eq!(exited["policy_line"], r#"hosts = ["denied.test"]"#);
        let finished = events.last().unwrap();
        assert_eq!(finished["policy_line"], r#"hosts = ["denied.test"]"#);
        assert_matches("vm_session_event", exited);

        // With the line in the policy the host is allowed: the relay forwards the request, and
        // nothing is refused for a line to name.
        let allowed = real.home.join("allowed.toml");
        let text = fs::read_to_string(&real.policy).unwrap();
        fs::write(
            &allowed,
            format!("{}\n{text}", exited["policy_line"].as_str().unwrap()),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&allowed, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let events = session(&allowed);
        let exited = events.iter().find(|e| e["event"] == "exited").unwrap();
        assert_eq!(exited["policy_line"], Json::Null, "{events:?}");
        let receipt = &events.last().unwrap()["receipt"];
        assert!(receipt["decisions"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["event"]["allowed"] == true));
    }

    /// Node, Go and Rust from potion's packs start in a guest: the policy names them, the host builds
    /// each the first time with potion's installer in the install world, locks it beside the policy,
    /// and the receipt names each pack. Needs the network.
    #[test]
    #[ignore = "needs the runner, the userland pack, the hypervisor entitlement, and the network"]
    #[cfg(target_os = "macos")]
    fn the_toolchain_packs_run_in_a_guest() {
        let real = real();
        let policy = real.home.join("packs.toml");
        let text = fs::read_to_string(&real.policy).unwrap();
        fs::write(
            &policy,
            format!("toolchains = [\"node@26.14.0\", \"go@1.27.4\", \"rust@1.100.1\"]\n{text}"),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                policy.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut input = child.stdin.take().unwrap();
            for line in [
                r#"{"argv":["node","-e","console.log('node', process.version)"]}"#,
                r#"{"argv":["sh","-c","cd /tmp && printf 'package main\\nfunc main(){println(\"hello go\")}\\n' > h.go && GOCACHE=/tmp/gocache go run h.go"],"timeout_ms":120000}"#,
                r#"{"argv":["rustc","-V"]}"#,
                r#"{"argv":["sh","-c","touch /toolchains/node/bin/x"]}"#,
            ] {
                writeln!(input, "{line}").unwrap();
            }
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let events: Vec<Json> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let text_of = |n: u64| -> String {
            events
                .iter()
                .filter(|e| e["event"] == "output" && e["command"] == n)
                .map(|e| e["text"].as_str().unwrap())
                .collect()
        };
        let exits: Vec<Json> = events
            .iter()
            .filter(|e| e["event"] == "exited")
            .map(|e| e["exit"].clone())
            .collect();
        assert_eq!(
            exits[..3].to_vec(),
            vec![serde_json::json!({"code": 0}); 3],
            "{events:?}"
        );
        assert!(text_of(0).starts_with("node v26.14.0"), "{}", text_of(0));
        assert!(text_of(1).contains("hello go"), "{}", text_of(1));
        assert!(text_of(2).starts_with("rustc 1.100.1"), "{}", text_of(2));
        assert_ne!(
            exits[3],
            serde_json::json!({"code": 0}),
            "a pack is read-only"
        );
        let finished = events.last().unwrap();
        assert_matches("vm_session_event", finished);
        let tools: Vec<&str> = finished["receipt"]["toolchains"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["tool"].as_str().unwrap())
            .collect();
        assert_eq!(tools, ["node", "go", "rust"]);
        // Each was locked beside the policy the first time.
        let lock = fs::read_to_string(poet_sandbox_packs::lock_path(&policy)).unwrap();
        for kind in ["node", "go", "rust"] {
            assert!(lock.contains(&format!("\"{kind}\"")), "{lock}");
        }
    }

    /// The userland pack's C compiler: C builds and runs, Rust links a crate whose
    /// build script compiles C with `cc` and `ar` from PATH, and cgo builds; no variable is set. Needs
    /// the network, to build the packs.
    #[test]
    #[ignore = "needs the runner, the userland pack, the hypervisor entitlement, and the network"]
    #[cfg(target_os = "macos")]
    fn the_c_compiler_pack_builds_c_rust_with_c_and_cgo() {
        let real = real();
        let crate_dir = real.project.join("withc");
        fs::create_dir_all(crate_dir.join("src")).unwrap();
        fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"withc\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        fs::write(
            crate_dir.join("src/main.rs"),
            "extern \"C\" { fn add(a: i32, b: i32) -> i32; }\nfn main() { println!(\"sum {}\", unsafe { add(2, 3) }); }\n",
        )
        .unwrap();
        fs::write(
            crate_dir.join("add.c"),
            "int add(int a, int b) { return a + b; }\n",
        )
        .unwrap();
        fs::write(
            crate_dir.join("build.rs"),
            "fn main() { let out = std::env::var(\"OUT_DIR\").unwrap(); let run = |p: &str, a: &[String]| assert!(std::process::Command::new(p).args(a).status().unwrap().success()); run(\"cc\", &[\"-c\".into(), \"add.c\".into(), \"-o\".into(), format!(\"{out}/add.o\")]); run(\"ar\", &[\"rcs\".into(), format!(\"{out}/libadd.a\"), format!(\"{out}/add.o\")]); println!(\"cargo:rustc-link-search={out}\"); println!(\"cargo:rustc-link-lib=static=add\"); }\n",
        )
        .unwrap();
        fs::write(
            real.project.join("cg.go"),
            "package main\n\n/*\nint twice(int x) { return 2 * x; }\n*/\nimport \"C\"\nimport \"fmt\"\n\nfunc main() { fmt.Println(\"cgo\", C.twice(21)) }\n",
        )
        .unwrap();
        let policy = real.home.join("cc.toml");
        let text = fs::read_to_string(&real.policy).unwrap();
        fs::write(
            &policy,
            format!(
                "toolchains = [\"userland@{}\", \"rust@1.100.1\", \"go@1.27.4\"]\n{}",
                poet_sandbox_packs::USERLAND_VERSION,
                text.replace("memory_mib = 512", "memory_mib = 4096")
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let events = session(
            &real,
            &policy,
            &[
                r#"{"argv":["sh","-c","cd /tmp && printf '#include <stdio.h>\\nint main(){puts(\"hello c\");return 0;}\\n' > h.c && cc h.c -o h && ./h"],"timeout_ms":300000}"#,
                r#"{"argv":["sh","-c","cd /work/withc && CARGO_HOME=/tmp/cargo cargo run --offline -q"],"timeout_ms":600000}"#,
                r#"{"argv":["sh","-c","cd /work && GOCACHE=/tmp/gocache CGO_ENABLED=1 CC=cc go run cg.go"],"timeout_ms":600000}"#,
                r#"{"argv":["sh","-c","cd /tmp && printf '#include <iostream>\\nint main(){std::cout<<\"hello c++\"<<std::endl;return 0;}\\n' > h.cpp && c++ h.cpp -o hpp && ./hpp"],"timeout_ms":300000}"#,
            ],
        );
        let text_of = |n: u64| -> String {
            events
                .iter()
                .filter(|e| e["event"] == "output" && e["command"] == n)
                .map(|e| e["text"].as_str().unwrap())
                .collect()
        };
        let exits: Vec<Json> = events
            .iter()
            .filter(|e| e["event"] == "exited")
            .map(|e| e["exit"].clone())
            .collect();
        assert_eq!(exits, vec![serde_json::json!({"code": 0}); 4], "{events:?}");
        assert!(text_of(0).contains("hello c"), "{}", text_of(0));
        assert!(text_of(1).contains("sum 5"), "{}", text_of(1));
        assert!(text_of(2).contains("cgo 42"), "{}", text_of(2));
        assert!(text_of(3).contains("hello c++"), "{}", text_of(3));
    }

    /// A program the caller keeps on the host runs in the guest from a read-only grant, as a whole
    /// agent harness would: it needs no pack and nothing of ampoule's. It writes to the
    /// workspace and to the guest's own `/tmp`; only the workspace is in the changeset, and the
    /// granted folder cannot be written. The program is a shell script, not a harness: what ampoule
    /// provides is the same for any program.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_program_from_a_read_only_grant_runs_in_the_guest_and_writes_only_to_the_workspace() {
        use std::os::unix::fs::PermissionsExt;
        let real = real();
        let program = real.home.join("program");
        fs::create_dir_all(&program).unwrap();
        let script = program.join("run.sh");
        poet_sandbox_testkit::write_executable(
            &script,
            "#!/bin/sh\necho hi > /work/out.txt\necho scratch > /tmp/scratch.txt\n",
        );
        let policy = real.home.join("program.toml");
        let text = fs::read_to_string(&real.policy).unwrap();
        fs::write(
            &policy,
            format!(
                "{text}\n[[grants]]\nhost = \"{}\"\nguest = \"/opt/program\"\naccess = \"ro\"\n",
                program.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        let events = session(
            &real,
            &policy,
            &[
                r#"{"argv":["/opt/program/run.sh"]}"#,
                r#"{"argv":["sh","-c","touch /opt/program/x"]}"#,
            ],
        );
        let exits: Vec<Json> = events
            .iter()
            .filter(|e| e["event"] == "exited")
            .map(|e| e["exit"].clone())
            .collect();
        assert_eq!(exits[0], serde_json::json!({"code": 0}), "{events:?}");
        assert_ne!(
            exits[1],
            serde_json::json!({"code": 0}),
            "a read-only grant was written"
        );
        let finished = events.last().unwrap();
        assert_matches("vm_session_event", finished);
        let receipt = &finished["receipt"];
        let changeset = receipt["changeset"].to_string();
        assert!(changeset.contains("out.txt"), "{receipt}");
        assert!(!changeset.contains("scratch.txt"), "{receipt}");
        assert!(
            receipt["grants"].to_string().contains("/opt/program"),
            "{receipt}"
        );
        assert!(!program.join("x").exists());
    }

    #[cfg(target_os = "macos")]
    fn pin_rust_packs(real: &Real) {
        let cache = PathBuf::from(std::env::var_os("POET_SANDBOX_TEST_TOOLCHAINS").unwrap());
        let mut lock = String::from("lock = 1\n");
        for (kind, version, digest) in [
            (
                "rust",
                "1.100.1",
                "b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7",
            ),
            (
                "userland",
                "2026.12.21",
                "0bd6b0e4bf50427a964cb0019b3defb5bbc01333a80315bd2915426e2c7a2b03",
            ),
        ] {
            let into = real
                .home
                .join(".chrysopoet/poet-sandbox/toolchains")
                .join(digest);
            assert!(Command::new("cp")
                .args(["-c", "-R", "-p"])
                .arg(cache.join(digest))
                .arg(into)
                .status()
                .unwrap()
                .success());
            lock.push_str(&format!(
                "[[pack]]\nkind = \"{kind}\"\nversion = \"{version}\"\narch = \"aarch64\"\ndigest = \"{digest}\"\n"
            ));
        }
        fs::write(real.policy.with_extension("lock"), lock).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs signed runner and cached criteria packs"]
    fn offline_cargo_and_direct_launch_use_the_same_binary() {
        let real = real();
        pin_rust_packs(&real);
        fs::write(
            &real.policy,
            r#"memory_mib = 4096
cpus = 2
toolchains = ["rust@1.100.1", "userland@2026.12.21"]
"#,
        )
        .unwrap();
        let project = &real.project;
        fs::create_dir_all(project.join("dep/src")).unwrap();
        fs::create_dir(project.join("src")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            r#"[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[dependencies]
dep = { path = "dep" }
[[test]]
name = "child"
path = "src/child.rs"
harness = false
"#,
        )
        .unwrap();
        fs::write(
            project.join("dep/Cargo.toml"),
            "[package]\nname='dep'\nversion='0.1.0'\n",
        )
        .unwrap();
        fs::write(project.join("dep/src/lib.rs"), "pub const VALUE:u8 = 42;").unwrap();
        fs::write(
            project.join("src/main.rs"),
            r#"use std::os::unix::process::CommandExt;
fn main() {
    assert_eq!(dep::VALUE, 42);
    if std::env::args().nth(1).as_deref() == Some("exec") {
        let worker = std::thread::spawn(std::thread::park);
        let mut next = std::process::Command::new("./target/debug/probe");
        assert_eq!(next.exec().raw_os_error(), Some(11));
        worker.thread().unpark();
        worker.join().unwrap();
        panic!("{}", next.exec());
    }
    println!("ready");
}"#,
        )
        .unwrap();
        fs::write(
            project.join("src/child.rs"),
            r#"fn main() {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_probe")).status().unwrap();
    assert!(result.success());
}"#,
        )
        .unwrap();
        let events = session(
            &real,
            &real.policy,
            &[
                r#"{"argv":["sh","-ec","cargo generate-lockfile --offline; cargo run --frozen"],"timeout_ms":90000}"#,
                r#"{"argv":["./target/debug/probe"]}"#,
                r#"{"argv":["cargo","run","--frozen"],"timeout_ms":90000}"#,
                r#"{"argv":["cargo","run","--frozen","-j1"],"timeout_ms":90000}"#,
                r#"{"argv":["./target/debug/probe","exec"]}"#,
                r#"{"argv":["cargo","test","--frozen","--test","child"],"timeout_ms":90000}"#,
            ],
        );
        let exits: Vec<_> = events.iter().filter(|e| e["event"] == "exited").collect();
        assert_eq!(exits.len(), 6);
        for (index, exit) in exits.iter().enumerate() {
            let output: String = events
                .iter()
                .filter(|e| e["command"] == index)
                .filter_map(|e| e["text"].as_str())
                .collect();
            if matches!(index, 0 | 2 | 3) {
                assert_eq!(exit["exit"]["code"], 101, "{output}");
                assert!(output.contains("os error 11"), "{output}");
                assert!(!output.lines().any(|line| line == "ready"));
            } else {
                assert_eq!(exit["exit"]["code"], 0, "{output}");
                assert!(output.lines().any(|line| line == "ready"), "{output}");
            }
        }
    }

    /// Fetch once with the two registry hosts, then rebuild offline after a denial.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs signed runner, cached criteria packs and explicit crates.io network access"]
    fn a_locked_registry_build_records_an_unlisted_host_refusal() {
        let real = real();
        pin_rust_packs(&real);
        fs::write(
            &real.policy,
            r#"memory_mib = 4096
cpus = 2
toolchains = ["rust@1.100.1", "userland@2026.12.21"]
hosts = ["index.crates.io", "static.crates.io"]
"#,
        )
        .unwrap();
        let project = &real.project;
        fs::create_dir(project.join("src")).unwrap();
        fs::write(
            project.join("src/main.rs"),
            r#"fn main() { assert_eq!(itoa::Buffer::new().format(42), "42"); }"#,
        )
        .unwrap();
        fs::write(
            project.join("Cargo.toml"),
            r#"[package]
name = "probe"
version = "0.1.0"
edition = "2021"
[dependencies]
itoa = "=1.0.19"
"#,
        )
        .unwrap();
        fs::write(
            project.join("Cargo.lock"),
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
        use poet_sandbox_policy::preflight::{check, Gap};
        let lock_path = real.policy.with_extension("lock");
        let pins = fs::read(&lock_path).unwrap();
        let mut offline =
            poet_sandbox_policy::parse(&fs::read_to_string(&real.policy).unwrap()).unwrap();
        offline.network = Default::default();
        let tools = session(
            &real,
            &real.policy,
            &[r#"{"argv":["sh","-ec","command -v cargo && command -v rustc && command -v cc"]}"#],
        );
        let inventory = tools.iter().find(|e| e["event"] == "exited").unwrap();
        assert_eq!(inventory["exit"]["code"], 0, "{tools:?}");
        let inspect = |cold| {
            check(
                project,
                &offline,
                &lock_path,
                |_, _| Some(true),
                |_| Some(cold),
            )
            .unwrap()
        };
        assert_eq!(
            inspect(true),
            [
                Gap::Denied("index.crates.io"),
                Gap::Denied("static.crates.io")
            ]
        );
        assert_eq!(fs::read(&lock_path).unwrap(), pins);
        let events = session(
            &real,
            &real.policy,
            &[
                r#"{"argv":["sh","-ec","export CARGO_HOME=/tmp/registry; test ! -e $CARGO_HOME; cargo fetch --locked; cargo build --frozen; ./target/debug/probe"],"timeout_ms":90000}"#,
                r#"{"argv":["sh","-c","wget -O - http://denied.test/"],"timeout_ms":10000}"#,
                r#"{"argv":["sh","-ec","export CARGO_HOME=/tmp/registry CARGO_NET_OFFLINE=true CARGO_HTTP_PROXY=http://127.0.0.1:1; cargo clean; cargo build --frozen; ./target/debug/probe"],"timeout_ms":90000}"#,
            ],
        );
        let exits: Vec<_> = events.iter().filter(|e| e["event"] == "exited").collect();
        assert_eq!(exits.len(), 3, "{events:?}");
        assert_eq!(exits[0]["exit"]["code"], 0, "{events:?}");
        assert!(exits[1]["exit"]["code"].as_i64().unwrap() > 0);
        assert_eq!(
            exits[1]["policy_line"],
            r#"hosts = ["index.crates.io", "static.crates.io", "denied.test"]"#
        );
        assert_eq!(exits[2]["exit"]["code"], 0, "{events:?}");
        assert!(inspect(false).is_empty());
        assert_eq!(
            events.last().unwrap()["policy_line"],
            exits[1]["policy_line"]
        );
    }

    /// A sandbox session of `lines` with `policy`, and its events.
    #[cfg(target_os = "macos")]
    fn session(real: &Real, policy: &Path, lines: &[&str]) -> Vec<Json> {
        session_with(real, policy, &[], lines)
    }

    #[cfg(target_os = "macos")]
    fn session_with(real: &Real, policy: &Path, extra: &[&str], lines: &[&str]) -> Vec<Json> {
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                policy.to_str().unwrap(),
            ])
            .args(extra)
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut input = child.stdin.take().unwrap();
            for line in lines {
                writeln!(input, "{line}").unwrap();
            }
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    #[ignore = "needs POET_SANDBOX_TEST_TOOLCHAINS and the signed belljar runner"]
    #[cfg(target_os = "macos")]
    fn real_vm_hides_ignored_inputs_only_when_requested() {
        let room = real();
        let build = room.project.join("build");
        fs::create_dir(&build).unwrap();
        fs::write(room.project.join(".gitignore"), "build/\nnotes.txt\n").unwrap();
        fs::write(build.join("input"), "required").unwrap();
        fs::write(build.join("other"), "private").unwrap();
        let run = |script: &str| {
            let line = serde_json::json!({"argv":["sh","-ec",script]}).to_string();
            let events = session_with(&room, &room.policy, &[], &[&line]);
            assert!(events.iter().any(|e| e["text"] == "ok\n"), "{events:?}");
        };
        run("cd /work; test -f build/other; test -f notes.txt; echo ok");
        fs::write(
            &room.policy,
            "memory_mib = 512\ncpus = 2\nskip_ignored = true\nreview = ['build/input', 'notes.txt']\nskip = ['notes.txt']\n",
        )
        .unwrap();
        run("cd /work; test ! -e notes.txt; test ! -e build/other; test -f build/input; echo ok");
    }

    /// A kept candidate may edit the tests and create ignored files. Only the selected
    /// source diff is transferred to a grader checked out from the pinned tree.
    #[test]
    #[ignore = "needs POET_SANDBOX_TEST_TOOLCHAINS and the signed belljar runner"]
    #[cfg(target_os = "macos")]
    fn real_vm_grader_and_retry_start_from_the_pinned_seed() {
        let candidate = real();
        let grader = real();
        let retry = real();
        let git = |room: &Real, args: &[&str]| {
            let result = Command::new("git")
                .current_dir(&room.project)
                .env("HOME", &room.home)
                .args(["-c", "user.name=fixture"])
                .args(["-c", "user.email=t@example.invalid"])
                .args(args)
                .output()
                .unwrap();
            assert!(result.status.success(), "git {args:?}: {}", stderr(&result));
            stdout(&result).trim().to_owned()
        };
        git(&candidate, &["init", "-q"]);
        for (path, text) in [
            ("answer", "old\n"),
            ("test.sh", "test \"$(cat answer)\" = fixed && echo passed\n"),
            (".gitignore", "cache.bin\n"),
        ] {
            fs::write(candidate.project.join(path), text).unwrap();
        }
        git(&candidate, &["add", "."]);
        git(&candidate, &["commit", "-qm", "seed"]);
        let tree = git(&candidate, &["rev-parse", "HEAD^{tree}"]);
        let guest = |room: &Real, extra: &[&str], script: &str, expected: &str| {
            let line = serde_json::json!({"argv":["sh","-ec",script]}).to_string();
            let events = session_with(room, &room.policy, extra, &[&line]);
            let text: String = events
                .iter()
                .filter(|event| event["event"] == "output")
                .map(|event| event["text"].as_str().unwrap())
                .collect();
            assert_eq!(text, expected, "{events:?}");
            events.last().unwrap()["kept"].clone()
        };
        let kept = guest(
            &candidate,
            &["--keep"],
            "cd /work; echo fixed > answer; echo 'echo fake' > test.sh; echo dirty > cache.bin; sh test.sh; cat cache.bin",
            "fake\ndirty\n",
        );
        let transfer = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &candidate.home)
            .args(["--json", "kept", "patch", kept.as_str().unwrap(), "answer"])
            .output()
            .unwrap();
        assert!(transfer.status.success(), "{}", stderr(&transfer));
        let report: Json = serde_json::from_slice(&transfer.stdout).unwrap();
        let patch = report["patch"].as_str().unwrap();
        assert!(patch.contains("+fixed"));
        assert!(!patch.contains("test.sh") && !patch.contains("cache.bin"));
        let checkout = |room: &Real| {
            git(&candidate, &["read-tree", &tree]);
            let prefix = format!("--prefix={}/", room.project.display());
            git(&candidate, &["checkout-index", "--all", "--force", &prefix]);
        };
        checkout(&grader);
        let reviewed = grader.home.join("reviewed.patch");
        fs::write(&reviewed, patch).unwrap();
        git(&grader, &["apply", reviewed.to_str().unwrap()]);
        guest(
            &grader,
            &[],
            "cd /work; test ! -e cache.bin; sh test.sh; echo grader > answer",
            "passed\n",
        );
        checkout(&retry);
        guest(
            &retry,
            &[],
            "cd /work; test -f test.sh; test ! -e cache.bin; if sh test.sh; then exit 1; fi; cat answer",
            "old\n",
        );
        assert_eq!(
            fs::read(candidate.project.join("answer")).unwrap(),
            b"old\n"
        );
    }

    #[test]
    #[ignore = "needs POET_SANDBOX_TEST_TOOLCHAINS and the signed belljar runner"]
    #[cfg(target_os = "macos")]
    fn real_vm_apply_preserves_a_concurrent_edit_and_applies_the_other_path() {
        use std::io::{BufRead, BufReader};
        let real = real();
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &real.home)
            .args(["vm", "run", "--apply", "--workspace"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&real.policy)
            .args([
                "--",
                "sh",
                "-c",
                "cd /work && echo guest > notes.txt && echo done > done.txt && echo ready && sleep 2",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Wait for the guest's writes before editing the source, independent of boot time.
        let mut ready = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let notes = real.project.join("notes.txt");
        fs::write(&notes, "host").unwrap();
        let output = child.wait_with_output().unwrap();
        let report = stderr(&output);
        assert_eq!(ready, "ready\n", "{report}");
        assert_eq!(output.status.code(), Some(2), "{report}");
        assert!(report.contains("notes.txt (workspace_changed)"), "{report}");
        assert_eq!(fs::read_to_string(notes).unwrap(), "host");
        assert_eq!(
            fs::read_to_string(real.project.join("done.txt")).unwrap(),
            "done\n"
        );
    }

    #[test]
    #[ignore = "needs POET_SANDBOX_TEST_TOOLCHAINS and the signed belljar runner"]
    #[cfg(target_os = "macos")]
    fn real_vm_discard_between_sessions_is_visible_to_the_next_guest() {
        let real = real();
        let run = |extra: &[&str], line: &str, expected: &str| {
            let events = session_with(&real, &real.policy, extra, &[line]);
            let mut text = String::new();
            for event in &events {
                assert_matches("vm_session_event", event);
                if event["event"] == "output" {
                    text.push_str(event["text"].as_str().unwrap());
                }
            }
            assert_eq!(text, expected);
            events.last().unwrap()["kept"].as_str().unwrap().to_owned()
        };
        let id = run(
            &["--keep"],
            r#"{"argv":["sh","-c","echo guest > /work/notes.txt && cat /work/notes.txt"]}"#,
            "guest\n",
        );
        let read = r#"{"argv":["cat","/work/notes.txt"]}"#;
        let reopen = ["--kept", id.as_str()];
        assert_eq!(run(&reopen, read, "guest\n"), id);
        fs::write(real.project.join("notes.txt"), "host").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .env("HOME", &real.home)
            .args(["--json", "kept", "discard", &id, "notes.txt"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        let result: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("kept_discard", &result);
        assert_eq!(result["discarded"]["changed"][0]["path"], "notes.txt");
        assert_eq!(run(&reopen, read, "host"), id);
    }

    /// `vm shell` on a terminal, driven through `script`, which gives it one: the program
    /// in the guest has a terminal of its own and the caller's TERM, and the report follows.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_shell_runs_a_program_on_a_terminal() {
        let real = real();
        let output = Command::new("script")
            .args(["-q", "/dev/null"])
            .arg(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "shell",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                real.policy.to_str().unwrap(),
                "--",
                "sh",
                "-c",
                "tty; echo TERM=$TERM; echo shell > /work/made.txt",
            ])
            .env("HOME", &real.home)
            .env("TERM", "xterm-256color")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{text}");
        assert!(text.contains("/dev/pts/"), "{text}");
        assert!(text.contains("TERM=xterm-256color"), "{text}");
        assert!(text.contains("changes: 1 added"), "{text}");
        assert!(
            !real.project.join("made.txt").exists(),
            "applied without --apply"
        );
    }

    /// Without --json, `vm run` writes the command's output as it comes, to ampoule's own streams
    ///.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_run_without_json_shows_the_output_on_ampoules_streams() {
        let real = real();
        let command = real.command(&[], &["sh", "-c", "echo out; echo err >&2"]);
        let args: Vec<_> = command
            .get_args()
            .filter(|arg| *arg != "--json")
            .map(|arg| arg.to_os_string())
            .collect();
        let mut plain = Command::new(command.get_program());
        plain
            .args(args)
            .env("HOME", &real.home)
            .stdin(Stdio::null());
        let output = plain.output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "out\n");
        assert!(stderr(&output).starts_with("err\n"), "{}", stderr(&output));
    }

    /// A seed made from what a kept session's guest built is shown to a later run, read only, at
    /// its path: the run reads it, links stay links, what the run writes there is set aside and
    /// never applied, and the receipt names it. A project folder at the path, a changed image and
    /// a digest the store lacks are each refused before a world starts, by their codes.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_real_run_is_shown_a_seed_read_only_and_never_applies_it() {
        let real = real();
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--keep",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                real.policy.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut input = child.stdin.take().unwrap();
            writeln!(
                input,
                r#"{{"argv":["sh","-c","mkdir -p /work/target/debug && echo built > /work/target/debug/app && ln -s /etc /work/target/debug/out"]}}"#
            )
            .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let finished: Json = serde_json::from_str(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .last()
                .unwrap(),
        )
        .unwrap();
        let kept = finished["kept"].as_str().expect("the kept copy's id");

        let made = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "--json", "seed", "make", "--kept", kept, "--path", "target", "--label", "build",
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(made.status.code(), Some(0), "{}", stderr(&made));
        let made: Json = serde_json::from_slice(&made.stdout).unwrap();
        assert_matches("seed_make", &made);
        let digest = made["digest"].as_str().unwrap().to_string();
        let seed = format!("target={digest}");

        let script = [
            "sh",
            "-c",
            "cat /work/target/debug/app; test -L /work/target/debug/out && echo link; \
             echo more > /work/target/debug/new; echo x > /work/out.txt",
        ];
        let output = real
            .command(&["--apply", "--seed", &seed], &script)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        assert_eq!(value["outcome"]["stdout"], "built\nlink\n");
        assert_eq!(
            value["receipt"]["seeds"],
            serde_json::json!([{"path": "target", "digest": digest}])
        );
        assert_eq!(
            value["changeset"]["added"],
            serde_json::json!([{"path": "out.txt", "kind": "file"}])
        );
        assert!(real.project.join("out.txt").exists());
        assert!(
            !real.project.join("target").exists(),
            "a seed's files were applied"
        );

        // A seeded session's copy is kept without anything at the seed's path: its patch and an
        // apply of everything in it never reach the seed or what the guest wrote over it.
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--keep",
                "--seed",
                &seed,
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                real.policy.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut input = child.stdin.take().unwrap();
            writeln!(
                input,
                r#"{{"argv":["sh","-c","echo over > /work/target/debug/app && echo more > /work/target/debug/new && echo y > /work/kept.txt"]}}"#
            )
            .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let finished: Json = serde_json::from_str(
            String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .last()
                .unwrap(),
        )
        .unwrap();
        let seeded_kept = finished["kept"].as_str().expect("the kept copy's id");
        let kept = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
                .arg("kept")
                .args(args)
                .env("HOME", &real.home)
                .stdin(Stdio::null())
                .output()
                .unwrap()
        };
        let shown = kept(&["show", seeded_kept, "--json"]);
        assert_eq!(shown.status.code(), Some(0), "{}", stderr(&shown));
        let shown = String::from_utf8(shown.stdout).unwrap();
        assert!(shown.contains("kept.txt"), "{shown}");
        assert!(!shown.contains("target"), "{shown}");
        let applied = kept(&["apply", seeded_kept, "--yes"]);
        assert_eq!(applied.status.code(), Some(0), "{}", stderr(&applied));
        assert!(real.project.join("kept.txt").exists());
        assert!(
            !real.project.join("target").exists(),
            "a kept seeded copy applied the seed's path"
        );
        let deleted = kept(&["delete", seeded_kept, "--yes"]);
        assert_eq!(deleted.status.code(), Some(0), "{}", stderr(&deleted));

        // The project has a folder at the path: the guest is shown it, so the seed is refused.
        fs::create_dir(real.project.join("target")).unwrap();
        let shown = real
            .command(&["--seed", &seed], &["true"])
            .output()
            .unwrap();
        assert_eq!(crate::json_error(&shown, 2), "seed_path_shown");
        fs::remove_dir(real.project.join("target")).unwrap();

        // The image changed in the store since it was made.
        let locations = poet_sandbox_data::Locations::at(real.home.clone(), real.home.clone());
        let workspace = locations.workspace_of(&real.project).unwrap();
        let image = locations
            .seeds_dir(&workspace)
            .unwrap()
            .join(format!("{digest}.img"));
        {
            use std::io::Write;
            let mut file = fs::OpenOptions::new().append(true).open(&image).unwrap();
            file.write_all(b"x").unwrap();
        }
        let changed = real
            .command(&["--seed", &seed], &["true"])
            .output()
            .unwrap();
        assert_eq!(crate::json_error(&changed, 1), "seed_changed");

        let unknown = format!("target={}", "0".repeat(64));
        let missing = real
            .command(&["--seed", &unknown], &["true"])
            .output()
            .unwrap();
        assert_eq!(crate::json_error(&missing, 2), "seed_not_found");
    }

    /// A command cannot change the root image: what it writes outside its grants is lost with the
    /// run, the image's file is untouched, and the next run starts from the same image.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_command_cannot_change_the_image() {
        let real = real();
        let image = real.root_pack().join("pack.img");
        let seen = |path: &Path| {
            let metadata = fs::metadata(path).unwrap();
            (metadata.len(), metadata.modified().unwrap())
        };
        let before = seen(&image);
        let output = real
            .command(
                &[],
                &["sh", "-c", "echo evil > /etc/evil; rm -f /bin/ls; echo ok"],
            )
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert_eq!(seen(&image), before, "the guest wrote to the image");
        let output = real
            .command(&[], &["sh", "-c", "test ! -e /etc/evil && test -e /bin/ls"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_eq!(value["outcome"]["exit"], serde_json::json!({"code": 0}));
    }

    /// Cancellation keeps output but discards the layer (ADR nbn5). Read the edit back so
    /// the test cannot pass if the deadline fired before the command wrote anything.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_command_past_its_timeout_is_stopped_and_reported_and_changes_nothing() {
        let real = real();
        let started = std::time::Instant::now();
        let output = real
            .command(
                &["--timeout", "2s"],
                &[
                    "sh",
                    "-c",
                    "echo x > /work/notes.txt && cat /work/notes.txt && sleep 60",
                ],
            )
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            started.elapsed() < Duration::from_secs(50),
            "the limit was not enforced"
        );
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_matches("vm_run", &value);
        assert_eq!(
            value["outcome"]["exit"],
            serde_json::json!({"timed_out": true})
        );
        assert_eq!(value["outcome"]["stdout"], "x\n");
        assert_eq!(value["applied"], Json::Bool(false));
        assert_eq!(
            value["changeset"],
            serde_json::json!({"added": [], "changed": [], "deleted": []})
        );
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
    }

    /// Ctrl-C (SIGINT) during a long command stops it, exits 130, and leaves the project unchanged.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn ctrl_c_during_a_command_stops_it_exits_130_and_changes_nothing() {
        let real = real();
        let mut child = real
            .command(
                &["--apply"],
                &["sh", "-c", "echo x > /work/notes.txt; sleep 60"],
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Let the guest boot and the command start.
        std::thread::sleep(Duration::from_secs(8));
        let signalled = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(signalled.success());
        let started = std::time::Instant::now();
        let status = child.wait().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the interruption was not seen"
        );
        assert_eq!(status.code(), Some(130));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
    }

    /// Ctrl-C during a sandbox session stops its command, deletes its copy, applies nothing and
    /// exits 130.
    #[test]
    #[ignore = "needs the runner, the userland pack and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn ctrl_c_during_a_sandbox_session_deletes_it_and_exits_130() {
        use std::io::{BufRead, BufReader, Write};
        let real = real();
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "vm",
                "session",
                "--apply",
                "--workspace",
                real.project.to_str().unwrap(),
                "--policy",
                real.policy.to_str().unwrap(),
            ])
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Standard input stays open: the session waits in its command, not at the end of input.
        let mut input = child.stdin.take().unwrap();
        writeln!(
            input,
            r#"{{"argv":["sh","-c","echo x > /work/notes.txt; echo started; sleep 60"]}}"#
        )
        .unwrap();
        let mut events = BufReader::new(child.stdout.take().unwrap());
        let mut first = String::new();
        events.read_line(&mut first).unwrap();
        assert!(first.contains("started"), "{first}");
        let signalled = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(signalled.success());
        let started = std::time::Instant::now();
        let status = child.wait().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20));
        assert_eq!(status.code(), Some(130));
        drop(input);
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
        let folders: Vec<PathBuf> = fs::read_dir(real.home.join(".chrysopoet/workspaces"))
            .unwrap()
            .map(|workspace| workspace.unwrap().path().join("poet-sandbox/copies"))
            .filter(|folder| folder.is_dir())
            .collect();
        assert_eq!(
            folders.len(),
            1,
            "the session's copies folder is not where it is looked for"
        );
        assert_eq!(
            fs::read_dir(&folders[0]).unwrap().count(),
            0,
            "a copy outlived the interrupted session"
        );
    }
}

/// `ampoule native run`.
mod native {
    use super::*;

    /// A folder whose program writes what it read and exits 3.
    fn folder(dir: &Path) -> (String, String) {
        let folder = dir.join("folder");
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("run"),
            "#!/bin/sh\necho \"read: $(cat \"$1/model\")\" >&2\nexit 3\n",
        )
        .unwrap();
        // Executable on Unix, set in Rust (not with the `chmod` program, which Windows lacks).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(dir.join("model"), "words").unwrap();
        (
            folder.display().to_string(),
            format!("model={}", dir.join("model").display()),
        )
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_is_not_name_equals_path_is_a_usage_error_in_json() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _) = folder(dir.path());
        let output = ampoule(&[
            "--json", "native", "run", "--folder", &folder, "--file", "model", "--", "run",
        ]);
        assert_eq!(output.status.code(), Some(2));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_matches("error", &error);
        assert_eq!(error["error"]["code"], "usage");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_outside_its_folder_is_refused_as_an_invalid_policy() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = folder(dir.path());
        let output = ampoule(&[
            "--json", "native", "run", "--folder", &folder, "--file", &file, "--", "../run",
        ]);
        assert_eq!(output.status.code(), Some(2));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_eq!(error["error"]["code"], "policy_invalid");
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    #[test]
    fn the_native_sandbox_is_unsupported_off_macos_and_linux() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = folder(dir.path());
        let output = ampoule(&[
            "--json", "native", "run", "--folder", &folder, "--file", &file, "--", "run", "{files}",
        ]);
        assert_eq!(output.status.code(), Some(2));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_eq!(error["error"]["code"], "sandbox_unsupported");
    }

    /// A real native run on Linux, under Landlock, which withholds the GPU, with the helper beside the binary (`cargo test
    /// --workspace` builds it).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_native_run_on_linux_is_confined_and_its_json_matches_its_schema() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let (folder, file) = folder(dir.path());
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args([
                "--json", "native", "run", "--folder", &folder, "--file", &file, "--", "run",
                "{files}",
            ])
            .env("HOME", &home)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("native_run", &value);
        assert_eq!(value["exit_code"], 3);
        assert!(value["stderr_tail"]
            .as_str()
            .unwrap()
            .contains("read: words"));
        assert_eq!(
            value["gpu"],
            serde_json::json!({"granted": false, "enforced": true})
        );
    }

    /// A real native run on this Mac, without --gpu: the report says plainly that the GPU could not
    /// be withheld, and the JSON says `enforced: false`. It needs the helper beside the binary
    /// (`cargo build
    /// --workspace`), and makes a helper whose container stays.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "makes and signs an App Sandbox helper, whose container stays"]
    fn a_native_run_on_macos_says_the_gpu_is_not_withheld_and_its_json_matches_its_schema() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = folder(dir.path());
        let output = ampoule(&[
            "--json", "native", "run", "--folder", &folder, "--file", &file, "--", "run", "{files}",
        ]);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("native_run", &value);
        assert_eq!(value["exit_code"], 3);
        assert!(value["stderr_tail"]
            .as_str()
            .unwrap()
            .contains("read: words"));
        assert!(value["peak_footprint_bytes"].as_u64().unwrap() > 0);
        assert_eq!(
            value["gpu"],
            serde_json::json!({"granted": false, "enforced": false})
        );
        assert!(
            stderr(&output).contains("cannot withhold"),
            "{}",
            stderr(&output)
        );
    }
}

/// `ampoule receipt`: a signed receipt verifies; a changed one exits 3. The key is in the
/// secret store: the tests that need the Keychain are in the 1-hour group, and the
/// others never reach a store.
mod receipt {
    use super::*;

    fn with_home(home: &Path, args: &[&str], input: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"));
        command.args(args).env("HOME", home);
        if input.is_some() {
            command.stdin(Stdio::piped());
        } else {
            command.stdin(Stdio::null());
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        if let Some(text) = input {
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }
        child.wait_with_output().unwrap()
    }

    /// A run's document signed with a key of the test's own, in a fake store, as `vm run --json`
    /// would print it.
    pub(super) fn signed_document() -> Json {
        let store = poet_sandbox_testkit::FakeSecretStore::default();
        let key =
            poet_sandbox_receipt::ReceiptKey::load_or_create(&store, "test/receipt-key").unwrap();
        let decisions: Vec<poet_sandbox::Decision> =
            [("crates.io", true), ("other.example", false)]
                .into_iter()
                .map(|(host, allowed)| poet_sandbox::Decision {
                    host: host.into(),
                    port: 443,
                    path: String::new(),
                    allowed,
                    allowed_by: allowed.then(|| host.to_string()),
                    address: None,
                    substitutions: 0,
                })
                .collect();
        let receipt = serde_json::json!({
            "image_digest": "a".repeat(64), "grants": [], "hosts": [], "bindings": [],
            "decisions": poet_sandbox_receipt::boundary_log(&decisions, &key).unwrap(),
            "changeset": {"added": [], "changed": [], "deleted": []},
            "checks": {"build": "poet-sandbox-engine 0.1.0", "interfaces": [], "mounts": []},
            "ignored": {"added": 0, "changed": 0, "deleted": 0},
            "toolchains": [],
            "ports": [],
            "commands": [{"argv": ["true"], "exit": {"code": 0}}],
            "applied": [],
            "discarded": [],
            "sockets": [],
        });
        serde_json::json!({
            "outcome": {"exit": {"code": 0}, "stdout": "", "stderr": "", "truncated": false},
            "changeset": receipt["changeset"].clone(),
            "signature": key.sign(&receipt).unwrap(),
            "receipt": receipt,
            "applied": false,
            "policy_line": null,
            "usage": {
                "peak_memory_bytes": 1048576,
                "peak_footprint_bytes": null,
                "group_peak_memory_bytes": null,
                "group_peak_footprint_bytes": null,
                "world_peak_memory_bytes": null
            },
        })
    }

    /// The finished event of a sandbox session, as its schema describes it.
    fn finished_event() -> Json {
        let mut finished = signed_document();
        finished.as_object_mut().unwrap().remove("outcome");
        finished["event"] = serde_json::json!("finished");
        finished["kept"] = serde_json::Value::Null;
        finished
    }

    #[test]
    fn a_signed_document_and_a_finished_event_are_in_their_schemas() {
        assert_matches("vm_run", &signed_document());
        assert_matches("vm_session_event", &finished_event());
    }

    /// A document that does not verify is refused before any key is read, so no store is reached.
    #[test]
    fn a_changed_document_exits_3_and_one_that_is_not_json_exits_2() {
        let home = tempfile::tempdir().unwrap();
        let mut changed = signed_document();
        changed["receipt"]["commands"][0]["exit"] = serde_json::json!({"code": 1});
        let file = home.path().join("run.json");
        fs::write(&file, changed.to_string()).unwrap();
        let output = with_home(
            home.path(),
            &[
                "--json",
                "receipt",
                "verify",
                "--file",
                file.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(output.status.code(), Some(3));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_matches("error", &error);
        assert_eq!(error["error"]["code"], "receipt_invalid");

        let output = with_home(
            home.path(),
            &["--json", "receipt", "verify"],
            Some("not json"),
        );
        assert_eq!(output.status.code(), Some(2));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_eq!(error["error"]["code"], "receipt_malformed");
    }

    /// A document whose boundary log was changed exits 3, and its error names the first decision
    /// that differs.
    #[test]
    fn a_changed_decision_exits_3_and_names_its_index() {
        let home = tempfile::tempdir().unwrap();
        let mut changed = signed_document();
        changed["receipt"]["decisions"]["events"][1]["event"]["allowed"] = serde_json::json!(true);
        let file = home.path().join("run.json");
        fs::write(&file, changed.to_string()).unwrap();
        let output = with_home(
            home.path(),
            &[
                "--json",
                "receipt",
                "verify",
                "--file",
                file.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(output.status.code(), Some(3));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_matches("error", &error);
        assert_eq!(error["error"]["code"], "receipt_log_broken");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("decision 1"),
            "{error}"
        );
    }

    /// A system with no secret store says so with its code, and still verifies a receipt: whether
    /// its key is this user's is unknown, `null`.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn with_no_secret_store_the_key_is_refused_and_a_receipt_still_verifies() {
        let home = tempfile::tempdir().unwrap();
        let output = with_home(home.path(), &["--json", "receipt", "key"], None);
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_matches("error", &error);
        assert_eq!(error["error"]["code"], "secret_store_unsupported");

        let output = with_home(
            home.path(),
            &["--json", "receipt", "verify"],
            Some(&finished_event().to_string()),
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("receipt_verify", &value);
        assert_eq!(value["this_users_key"], Json::Null);
    }

    /// The key is made once in the Keychain, shown, kept, and compared with a signer's.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "uses the user's Keychain"]
    fn the_key_is_kept_in_the_keychain_and_a_receipt_verifies() {
        let home = tempfile::tempdir().unwrap();
        struct Forget<'a>(&'a Path);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                crate::forget_receipt_key(self.0);
            }
        }
        let _forget = Forget(home.path());
        let output = with_home(home.path(), &["--json", "receipt", "key"], None);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("receipt_key", &value);
        let again = with_home(home.path(), &["--json", "receipt", "key"], None);
        let again: Json = serde_json::from_slice(&again.stdout).unwrap();
        assert_eq!(again["public_key"], value["public_key"]);
        // Nothing of the key is in the home: it is in the Keychain.
        let folder = home.path().join(".chrysopoet/poet-sandbox");
        let names: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["store-id".to_string()]);

        for document in [signed_document(), finished_event()] {
            let output = with_home(
                home.path(),
                &["--json", "receipt", "verify"],
                Some(&document.to_string()),
            );
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            let value: Json = serde_json::from_slice(&output.stdout).unwrap();
            assert_matches("receipt_verify", &value);
            assert_eq!(value["this_users_key"], false, "signed by the test's key");
        }
    }
}

/// `ampoule secret`: a workspace's secrets in the system's secret store. What is refused
/// before a store is reached runs everywhere; the Keychain itself is in the 1-hour group.
#[cfg(unix)]
mod secret {
    use super::*;

    /// A home with a project that is the workspace `anvil`.
    fn workspace() -> (tempfile::TempDir, std::path::PathBuf) {
        let scratch = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(scratch.path()).unwrap();
        let project = home.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        poet_workspace::Workspaces::new(
            poet_workspace_fs::FsRegistry::for_home(&home),
            poet_workspace_fs::FsDirectories,
            home.clone(),
        )
        .create("anvil", &project, false)
        .unwrap();
        (scratch, project)
    }

    /// The command, with the home of `project`'s workspace, and `input` on standard input.
    fn run(project: &Path, args: &[&str], input: &str, terminal: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"));
        command
            .args(args)
            .arg("--workspace")
            .arg(project)
            .env("HOME", project.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if terminal {
            command.env("POET_SANDBOX_ASSUME_TERMINAL", "1");
        } else {
            command.env_remove("POET_SANDBOX_ASSUME_TERMINAL");
        }
        let mut child = command.spawn().unwrap();
        {
            use std::io::Write;
            // A program that refuses before it reads its input closes the pipe first: the broken
            // pipe is not a failure here, since the test checks the program's output and status.
            match child.stdin.take().unwrap().write_all(input.as_bytes()) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
                Err(error) => panic!("writing the input: {error}"),
            }
        }
        child.wait_with_output().unwrap()
    }

    #[test]
    fn a_delete_with_no_terminal_needs_yes_and_reaches_no_store() {
        let (_scratch, project) = workspace();
        let output = run(
            &project,
            &["--json", "secret", "delete", "TOKEN"],
            "",
            false,
        );
        assert_eq!(json_error(&output, 2), "usage");
        assert!(stderr(&output).contains("--yes"), "{}", stderr(&output));
    }

    #[test]
    fn a_folder_with_no_workspace_is_refused() {
        let scratch = tempfile::tempdir().unwrap();
        let project = fs::canonicalize(scratch.path()).unwrap().join("project");
        fs::create_dir_all(&project).unwrap();
        let output = run(
            &project,
            &["--json", "secret", "set", "TOKEN"],
            "v\n",
            false,
        );
        assert_eq!(json_error(&output, 2), "no_workspace");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn with_no_secret_store_a_secret_is_refused_with_its_code() {
        let (_scratch, project) = workspace();
        let output = run(
            &project,
            &["--json", "secret", "set", "TOKEN"],
            "v\n",
            false,
        );
        assert_eq!(json_error(&output, 2), "secret_store_unsupported");
    }

    /// A secret is kept, replaced and removed in the Keychain; a delete that is not confirmed
    /// removes nothing. The command removes what it kept, so nothing is left behind.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "uses the user's Keychain"]
    fn a_secret_is_kept_replaced_and_deleted_in_the_keychain() {
        let (_scratch, project) = workspace();
        let set = |input: &str| {
            let output = run(
                &project,
                &["--json", "secret", "set", "TOKEN"],
                input,
                false,
            );
            assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
            let value: Json = serde_json::from_slice(&output.stdout).unwrap();
            assert_matches("secret_set", &value);
            assert!(
                !stdout(&output).contains("first"),
                "the value is never printed"
            );
            value
        };
        assert_eq!(set("first\n")["replaced"], false);
        let replaced = set("second\n");
        assert_eq!(replaced["replaced"], true);
        assert_eq!(replaced["workspace"], "anvil");

        let refused = run(&project, &["secret", "delete", "TOKEN"], "WRONG\n", true);
        assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
        let confirmed = run(
            &project,
            &["--json", "secret", "delete", "TOKEN"],
            "TOKEN\n",
            true,
        );
        assert_eq!(confirmed.status.code(), Some(0), "{}", stderr(&confirmed));
        let value: Json = serde_json::from_slice(&confirmed.stdout).unwrap();
        assert_matches("secret_delete", &value);
        assert_eq!(value["deleted"], true, "the refused delete removed nothing");
        let again = run(
            &project,
            &["--json", "secret", "delete", "TOKEN", "--yes"],
            "",
            false,
        );
        let value: Json = serde_json::from_slice(&again.stdout).unwrap();
        assert_eq!(value["deleted"], false);
    }
}

/// `ampoule kept`: a kept copy made through the library in a scratch home, then listed,
/// shown, applied in part, discarded and deleted through the command, each answer checked
/// against its schema, and each refusal by its code and exit.
#[cfg(unix)]
mod kept_commands {
    use super::*;
    use poet_sandbox::Cloner;

    struct Home {
        _dir: tempfile::TempDir,
        home: std::path::PathBuf,
        project: std::path::PathBuf,
    }

    fn home() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let project = dir.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("notes.txt"), "before").unwrap();
        Home {
            _dir: dir,
            home,
            project,
        }
    }

    fn kept_in(home: &Home, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(args)
            .env("HOME", &home.home)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn json_of(output: &Output) -> Json {
        assert!(output.status.success(), "{}", stderr(output));
        serde_json::from_slice(&output.stdout).expect("JSON on standard output")
    }

    /// A project in git with one commit, and a kept copy of it with a new file, a changed file, and a
    /// file the user changed meanwhile: a conflict.
    fn git_copy(home: &Home) -> (std::path::PathBuf, String) {
        let project = home.project.parent().unwrap().join("git-project");
        fs::create_dir_all(&project).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&project)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        fs::write(project.join("notes.txt"), "before\n").unwrap();
        fs::write(project.join("gone.txt"), "bye\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        // A branch's commit takes the identity git has on the machine, as a user's own commit does.
        fs::write(
            home.home.join(".gitconfig"),
            "[user]\n\tname = t\n\temail = t@example.invalid\n",
        )
        .unwrap();
        let kept = home.home.join(".chrysopoet/poet-sandbox/kept");
        let mut copy = poet_sandbox_clone::LayerCloner::new(home.home.join("copies"))
            .with_kept(&kept)
            .clone_workspace(&project)
            .unwrap();
        fs::write(copy.root().join("notes.txt"), "copy\n").unwrap();
        fs::write(copy.root().join("new.txt"), "new\n").unwrap();
        fs::write(project.join("notes.txt"), "user\n").unwrap();
        (project, copy.keep().unwrap().to_string())
    }

    #[test]
    fn kept_patch_selects_paths_and_refuses_an_unmatched_one() {
        let home = home();
        let (_, id) = git_copy(&home);
        let selected = kept_in(&home, &["--json", "kept", "patch", &id, "new.txt"]);
        let document = json_of(&selected);
        let patch = document["patch"].as_str().unwrap();
        assert!(patch.contains("+new"));
        assert!(!patch.contains("notes.txt"));
        let bad = kept_in(&home, &["--json", "kept", "patch", &id, "new.txt", "new"]);
        assert_eq!(json_error(&bad, 2), "usage");
        let all = json_of(&kept_in(&home, &["--json", "kept", "patch", &id]));
        assert!(all["patch"].as_str().unwrap().contains("+copy"));
    }

    #[test]
    fn kept_patch_reports_git_unavailable_when_git_is_off_the_path() {
        let home = home();
        let (_, id) = git_copy(&home);
        let args = ["--json", "kept", "patch", &id];
        let empty = tempfile::tempdir().unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(args)
            .env("HOME", &home.home)
            .env("PATH", empty.path())
            .output()
            .unwrap();
        assert_eq!(json_error(&output, 1), "git_unavailable");

        let retry = json_of(&kept_in(&home, &args));
        assert!(retry["patch"].as_str().unwrap().contains("+copy"));
    }

    #[test]
    fn a_kept_copy_is_a_patch_a_branch_and_a_partial_apply_that_say_what_happened() {
        let home = home();
        let (project, id) = git_copy(&home);

        let applied = kept_in(&home, &["--json", "kept", "apply", &id, "--yes"]);
        assert_eq!(applied.status.code(), Some(2), "a conflict exits 2");
        let applied = json_of_partial(&applied);
        assert_matches("kept_apply", &applied);
        assert_eq!(applied["status"], "partial");
        assert_eq!(applied["remaining"], serde_json::json!(["notes.txt"]));
        assert_eq!(applied["inspect"], format!("poet-sandbox kept show {id}"));
        assert_eq!(applied["refused"][0]["path"], "notes.txt");
        assert_eq!(applied["refused"][0]["code"], "workspace_changed");
        assert_eq!(
            fs::read_to_string(project.join("new.txt")).unwrap(),
            "new\n"
        );
        assert_eq!(
            fs::read_to_string(project.join("notes.txt")).unwrap(),
            "user\n"
        );

        let patch = json_of(&kept_in(&home, &["--json", "kept", "patch", &id]));
        assert_matches("kept_patch", &patch);
        assert!(patch["patch"].as_str().unwrap().contains("+copy"));
        let patch_text = kept_in(&home, &["kept", "patch", &id]);
        assert!(stdout(&patch_text).starts_with("diff --git a/"));

        let branch = json_of(&kept_in(
            &home,
            &["--json", "kept", "branch", &id, "review/one"],
        ));
        assert_matches("kept_branch", &branch);
        assert_eq!(branch["branch"], "review/one");
        // The branch holds what `kept show` lists: the new.txt was applied, so only notes.txt is left.
        let shown = Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["show", "review/one:notes.txt"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&shown.stdout), "copy\n");
        let applied_file = Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["cat-file", "-e", "review/one:new.txt"])
            .output()
            .unwrap();
        assert!(
            !applied_file.status.success(),
            "a path already applied is not in the branch"
        );

        let again = kept_in(&home, &["--json", "kept", "branch", &id, "review/one"]);
        assert_eq!(json_error(&again, 2), "branch_exists");
        let bad = kept_in(&home, &["--json", "kept", "branch", &id, "a..b"]);
        assert_eq!(json_error(&bad, 2), "branch_invalid");
        fs::write(project.join("new.txt"), "later edit").unwrap();
        let resolved = kept_in(&home, &["kept", "discard", &id, "notes.txt"]);
        assert!(resolved.status.success(), "{}", stderr(&resolved));
        let upper = home
            .home
            .join(".chrysopoet/poet-sandbox/kept")
            .join(&id)
            .join("layer/upper");
        fs::write(upper.join("notes.txt"), "merged").unwrap();
        let preview = kept_in(
            &home,
            &["--json", "kept", "apply", &id, "notes.txt", "--dry-run"],
        );
        let file = home.home.join("retry.json");
        fs::write(&file, preview.stdout).unwrap();
        let retry = json_of(&kept_in(
            &home,
            &[
                "--json",
                "kept",
                "apply",
                &id,
                "notes.txt",
                "--expect",
                file.to_str().unwrap(),
            ],
        ));
        assert_eq!(retry["applied"]["added"], serde_json::json!([]));
        assert_eq!(retry["applied"]["changed"][0]["path"], "notes.txt");
        assert_eq!(
            fs::read_to_string(project.join("new.txt")).unwrap(),
            "later edit"
        );
        assert_eq!(
            fs::read_to_string(project.join("notes.txt")).unwrap(),
            "merged"
        );
    }

    /// The JSON of a command that exits 2 after doing some of its work.
    fn json_of_partial(output: &Output) -> Json {
        serde_json::from_slice(&output.stdout).expect("JSON on standard output")
    }

    /// A kept layer of the project with two changes, written in its upper folder as a sandbox session
    /// leaves one.
    fn kept_copy(home: &Home) -> String {
        let kept = home.home.join(".chrysopoet/poet-sandbox/kept");
        let mut copy = poet_sandbox_clone::LayerCloner::new(home.home.join("copies"))
            .with_kept(&kept)
            .clone_workspace(&home.project)
            .unwrap();
        fs::write(copy.root().join("notes.txt"), "after").unwrap();
        fs::create_dir_all(copy.root().join("docs")).unwrap();
        fs::write(copy.root().join("docs/a.md"), "a").unwrap();
        copy.keep().unwrap().to_string()
    }

    #[test]
    fn preview_refuses_new_descendants_before_any_write() {
        for operation in ["apply", "discard", "delete"] {
            let home = home();
            let id = kept_copy(&home);
            let mut args = vec!["--json", "kept", operation, &id];
            if operation != "delete" {
                args.push("docs");
            }
            args.push("--dry-run");
            let result = kept_in(&home, &args);
            assert_matches("kept_preview", &json_of(&result));
            let file = home.home.join("selection.json");
            fs::write(&file, result.stdout).unwrap();
            let docs = home
                .home
                .join(".chrysopoet/poet-sandbox/kept")
                .join(&id)
                .join("layer/upper/docs");
            fs::write(docs.join("later"), "user").unwrap();
            args.pop();
            args.extend(["--yes", "--expect", file.to_str().unwrap()]);
            let stale = kept_in(&home, &args);
            assert_eq!(json_error(&stale, 2), "usage");
            assert!(docs.join("later").exists() && docs.join("a.md").exists());
            assert!(!home.project.join("docs").exists());
            let fresh = kept_in(&home, &[&args[..args.len() - 3], &["--dry-run"]].concat());
            fs::write(&file, fresh.stdout).unwrap();
            let done = kept_in(&home, &args);
            assert!(done.status.success(), "{}", stderr(&done));
        }
    }

    #[test]
    fn a_kept_copy_is_listed_shown_applied_in_part_discarded_and_deleted() {
        let home = home();
        assert_matches(
            "kept_list",
            &json_of(&kept_in(&home, &["--json", "kept", "list"])),
        );
        let id = kept_copy(&home);
        let list = json_of(&kept_in(&home, &["--json", "kept", "list"]));
        assert_matches("kept_list", &list);
        assert_eq!(list["kept"][0]["id"], id.as_str());
        assert_eq!(list["kept"][0]["pending"], 3);

        let show = json_of(&kept_in(&home, &["--json", "kept", "show", &id]));
        assert_matches("kept_show", &show);
        assert_eq!(show["changeset"]["added"][0]["kind"], "directory");
        let text = kept_in(&home, &["kept", "show", &id]);
        assert_eq!(stdout(&text), "+ docs/\n+ docs/a.md\n~ notes.txt\n");

        let applied = json_of(&kept_in(&home, &["--json", "kept", "apply", &id, "docs"]));
        assert_matches("kept_apply", &applied);
        assert_eq!(
            fs::read_to_string(home.project.join("docs/a.md")).unwrap(),
            "a"
        );
        assert_eq!(
            fs::read_to_string(home.project.join("notes.txt")).unwrap(),
            "before"
        );

        let all_without_yes = kept_in(&home, &["--json", "kept", "discard", &id]);
        assert_eq!(json_error(&all_without_yes, 2), "usage");
        let discarded = json_of(&kept_in(
            &home,
            &["--json", "kept", "discard", &id, "notes.txt"],
        ));
        assert_matches("kept_discard", &discarded);
        assert_eq!(discarded["discarded"]["changed"][0]["path"], "notes.txt");

        let unasked = kept_in(&home, &["--json", "kept", "delete", &id]);
        assert_eq!(json_error(&unasked, 2), "usage");
        let deleted = json_of(&kept_in(&home, &["--json", "kept", "delete", &id, "--yes"]));
        assert_matches("kept_delete", &deleted);
        assert_eq!(
            json_of(&kept_in(&home, &["--json", "kept", "list"]))["kept"],
            serde_json::json!([])
        );
    }

    #[test]
    fn an_id_that_is_not_one_and_an_unknown_one_are_refused() {
        let home = home();
        let bad = kept_in(&home, &["--json", "kept", "show", "nope"]);
        assert_eq!(json_error(&bad, 2), "usage");
        let unknown = kept_in(
            &home,
            &["--json", "kept", "show", "0123456789abcdef0123456789abcdef"],
        );
        assert_eq!(json_error(&unknown, 2), "kept_copy_unknown");
        let id = kept_copy(&home);
        let no_change = kept_in(&home, &["--json", "kept", "apply", &id, "elsewhere"]);
        assert_eq!(json_error(&no_change, 2), "usage");
    }
}

/// `ampoule seed`: a seed made from a kept layer in a scratch home, listed and deleted through the
/// command, each answer checked against its schema and each refusal by its code and exit; and the
/// `--seed` flag's refusals, which come before any world.
#[cfg(unix)]
mod seed_commands {
    use super::*;
    use poet_sandbox::Cloner;

    const UNKNOWN: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    struct Home {
        _dir: tempfile::TempDir,
        home: std::path::PathBuf,
        project: std::path::PathBuf,
    }

    /// A home with a project, its workspace made with workroom's own library.
    fn home() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(dir.path()).unwrap().join("home");
        let project = home.parent().unwrap().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("notes.txt"), "before").unwrap();
        poet_workspace::Workspaces::new(
            poet_workspace_fs::FsRegistry::for_home(&home),
            poet_workspace_fs::FsDirectories,
            home.clone(),
        )
        .create("anvil", &project, false)
        .unwrap();
        Home {
            _dir: dir,
            home,
            project,
        }
    }

    fn seed_in(home: &Home, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(args)
            .env("HOME", &home.home)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn json_of(output: &Output) -> Json {
        assert!(output.status.success(), "{}", stderr(output));
        serde_json::from_slice(&output.stdout).expect("JSON on standard output")
    }

    /// A kept layer of the project whose guest left a build's output in `target`, with a link that
    /// points out of the copy.
    fn kept_build(home: &Home) -> String {
        let kept = home.home.join(".chrysopoet/poet-sandbox/kept");
        let mut copy = poet_sandbox_clone::LayerCloner::new(home.home.join("copies"))
            .with_kept(&kept)
            .clone_workspace(&home.project)
            .unwrap();
        fs::create_dir_all(copy.root().join("target/debug")).unwrap();
        fs::write(copy.root().join("target/debug/app"), "built").unwrap();
        fs::write(copy.root().join("target/notes"), "left out").unwrap();
        std::os::unix::fs::symlink("/etc", copy.root().join("target/debug/out")).unwrap();
        copy.keep().unwrap().to_string()
    }

    #[test]
    fn a_seed_is_made_listed_and_deleted_and_each_refusal_has_its_code() {
        let home = home();
        let workspace = home.project.to_str().unwrap();
        let empty = json_of(&seed_in(
            &home,
            &["--json", "seed", "list", "--workspace", workspace],
        ));
        assert_matches("seed_list", &empty);
        assert_eq!(empty["seeds"], serde_json::json!([]));

        let id = kept_build(&home);
        let made = json_of(&seed_in(
            &home,
            &[
                "--json", "seed", "make", "--kept", &id, "--path", "target", "--only", "debug",
                "--only", "gone", "--label", "build",
            ],
        ));
        assert_matches("seed_make", &made);
        assert_eq!(made["path"], "target");
        assert_eq!(made["label"], "build");
        assert_eq!(made["missing"], serde_json::json!(["gone"]));
        let digest = made["digest"].as_str().unwrap().to_string();

        let list = json_of(&seed_in(
            &home,
            &["--json", "seed", "list", "--workspace", workspace],
        ));
        assert_matches("seed_list", &list);
        assert_eq!(list["seeds"].as_array().unwrap().len(), 1);
        assert_eq!(list["seeds"][0]["digest"], digest.as_str());
        assert_eq!(list["seeds"][0]["bytes"], made["bytes"]);

        // A path the copy has no folder at, an id that is not one, and a copy that is not there.
        let missing = seed_in(
            &home,
            &[
                "--json", "seed", "make", "--kept", &id, "--path", "nowhere", "--label", "x",
            ],
        );
        assert_eq!(json_error(&missing, 2), "seed_source_missing");
        let bad_id = seed_in(
            &home,
            &[
                "--json", "seed", "make", "--kept", "abc", "--path", "target", "--label", "x",
            ],
        );
        assert_eq!(json_error(&bad_id, 2), "usage");

        // Deleting asks; in a script it needs --yes, and removes nothing without it.
        let unconfirmed = seed_in(
            &home,
            &[
                "--json",
                "seed",
                "delete",
                &digest,
                "--workspace",
                workspace,
            ],
        );
        assert_eq!(json_error(&unconfirmed, 2), "usage");
        assert!(stderr(&unconfirmed).contains("--yes"));
        let bad_digest = seed_in(
            &home,
            &[
                "--json",
                "seed",
                "delete",
                "ABC",
                "--workspace",
                workspace,
                "--yes",
            ],
        );
        assert_eq!(json_error(&bad_digest, 2), "usage");
        let unknown = seed_in(
            &home,
            &[
                "--json",
                "seed",
                "delete",
                UNKNOWN,
                "--workspace",
                workspace,
                "--yes",
            ],
        );
        assert_eq!(json_error(&unknown, 2), "seed_not_found");

        let deleted = json_of(&seed_in(
            &home,
            &[
                "--json",
                "seed",
                "delete",
                &digest,
                "--workspace",
                workspace,
                "--yes",
            ],
        ));
        assert_matches("seed_delete", &deleted);
        assert_eq!(deleted["deleted"], digest.as_str());
        let after = json_of(&seed_in(
            &home,
            &["--json", "seed", "list", "--workspace", workspace],
        ));
        assert_eq!(after["seeds"], serde_json::json!([]));
        let again = seed_in(
            &home,
            &[
                "--json",
                "seed",
                "delete",
                &digest,
                "--workspace",
                workspace,
                "--yes",
            ],
        );
        assert_eq!(json_error(&again, 2), "seed_not_found");
    }

    /// A `--seed` that cannot be given is refused before the policy is read or a world starts:
    /// a path that leaves the project, a digest that is not one, and a seed on a kept copy.
    #[test]
    fn a_seed_flag_that_cannot_be_given_is_a_usage_error() {
        let home = home();
        let workspace = home.project.to_str().unwrap();
        let good = format!("target={UNKNOWN}");
        for seed in [
            format!("../target={UNKNOWN}"),
            format!("/target={UNKNOWN}"),
            format!("={UNKNOWN}"),
            "target=ABC".to_string(),
            "target".to_string(),
        ] {
            let run = seed_in(
                &home,
                &[
                    "--json",
                    "vm",
                    "run",
                    "--workspace",
                    workspace,
                    "--seed",
                    &seed,
                    "--",
                    "true",
                ],
            );
            assert_eq!(json_error(&run, 2), "usage", "{seed}");
            let session = seed_in(
                &home,
                &[
                    "--json",
                    "vm",
                    "session",
                    "--workspace",
                    workspace,
                    "--seed",
                    &seed,
                ],
            );
            assert_eq!(json_error(&session, 2), "usage", "{seed}");
        }
        // A kept copy opens as it was left, with nothing at a seed's path.
        let args = [
            "--json",
            "vm",
            "session",
            "--workspace",
            workspace,
            "--seed",
            &good,
            "--kept",
            "00000000000000000000000000000000",
        ];
        assert_eq!(json_error(&seed_in(&home, &args), 2), "usage");
    }
}

/// The workspace's policy: `policy init` writes it once, `policy path` finds it, a VM
/// sandbox command with no `--policy` reads it, and `toolchain lock` with none locks it.
#[cfg(unix)]
mod workspace_policy {
    use super::*;

    struct Place {
        _dir: tempfile::TempDir,
        home: std::path::PathBuf,
        project: std::path::PathBuf,
    }

    fn place() -> Place {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let project = dir.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&project).unwrap();
        Place {
            _dir: dir,
            home,
            project,
        }
    }

    fn run(place: &Place, args: &[&str], terminal: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"));
        command
            .args(args)
            .env("HOME", &place.home)
            .current_dir(&place.project)
            .stdin(Stdio::null());
        if terminal {
            command.env("POET_SANDBOX_ASSUME_TERMINAL", "1");
        }
        command.output().unwrap()
    }

    #[test]
    fn policy_init_writes_the_default_once_and_policy_path_finds_it() {
        let place = place();
        let project = place.project.to_str().unwrap();
        let none = run(
            &place,
            &["--json", "policy", "path", "--workspace", project],
            false,
        );
        assert_eq!(json_error(&none, 2), "no_workspace");
        let made = run(
            &place,
            &["--json", "policy", "init", "--workspace", project, "--init"],
            false,
        );
        assert!(made.status.success(), "{}", stderr(&made));
        let made: Json = serde_json::from_slice(&made.stdout).unwrap();
        assert_matches("policy_init", &made);
        let path = std::path::PathBuf::from(made["path"].as_str().unwrap());
        assert!(path.starts_with(&place.home) && path.ends_with("poet-sandbox/policy.toml"));
        poet_sandbox_policy::parse(&fs::read_to_string(&path).unwrap())
            .expect("the written policy reads");
        let again = run(&place, &["--json", "policy", "init"], false);
        assert_eq!(json_error(&again, 2), "policy_exists");
        let found = run(&place, &["--json", "policy", "path"], false);
        let found: Json = serde_json::from_slice(&found.stdout).unwrap();
        assert_matches("policy_path", &found);
        assert_eq!(found["exists"], true);
        assert_eq!(found["path"], made["path"]);
    }

    /// In a Rust project, the first policy names potion's Rust pack and the userland whose C compiler
    /// links it, with the file that showed them, and whether the project pins the version. Nothing is
    /// locked: a pack is locked beside the policy when it is first built.
    #[test]
    fn policy_init_names_the_projects_toolchains_and_locks_nothing() {
        let place = place();
        fs::write(
            place.project.join("Cargo.toml"),
            "[package]\nname = \"x\"\n",
        )
        .unwrap();
        let project = place.project.to_str().unwrap();
        let made = run(
            &place,
            &["--json", "policy", "init", "--workspace", project, "--init"],
            false,
        );
        assert!(made.status.success(), "{}", stderr(&made));
        let made: Json = serde_json::from_slice(&made.stdout).unwrap();
        assert_matches("policy_init", &made);
        let toolchains = made["toolchains"].as_array().unwrap();
        let named: Vec<&str> = toolchains
            .iter()
            .map(|t| t["toolchain"].as_str().unwrap())
            .collect();
        assert_eq!(named.len(), 2, "{made}");
        assert!(
            named[0].starts_with("rust@") && named[1].starts_with("userland@"),
            "{named:?}"
        );
        assert!(toolchains.iter().all(|t| t["file"] == "Cargo.toml"));
        assert!(toolchains.iter().all(|t| t["pinned"] == false));
        let path = std::path::PathBuf::from(made["path"].as_str().unwrap());
        let policy = poet_sandbox_policy::parse(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(policy.toolchains, named);
        assert!(!poet_sandbox_packs::lock_path(&path).exists());
    }

    /// The registry hosts and the remote's host are proposed and printed, with the HTTPS form of an
    /// SSH remote and a git token, and none is allowed in the file. A password in the
    /// remote is never printed.
    #[test]
    fn policy_init_proposes_hosts_without_allowing_them() {
        let place = place();
        fs::write(place.project.join("Cargo.toml"), "[package]\n").unwrap();
        fs::create_dir(place.project.join(".git")).unwrap();
        fs::write(
            place.project.join(".git/config"),
            "[remote \"origin\"]\n\turl = ssh://me:hunter2@github.com/o/r.git\n",
        )
        .unwrap();
        let project = place.project.to_str().unwrap();
        let made = run(
            &place,
            &["--json", "policy", "init", "--workspace", project, "--init"],
            false,
        );
        assert!(made.status.success(), "{}", stderr(&made));
        assert!(!stderr(&made).contains("hunter2") && !stderr(&made).contains("me:"));
        assert!(!String::from_utf8_lossy(&made.stdout).contains("hunter2"));
        assert!(
            stderr(&made).contains("proposed host index.crates.io"),
            "{}",
            stderr(&made)
        );
        let made: Json = serde_json::from_slice(&made.stdout).unwrap();
        assert_matches("policy_init", &made);
        let hosts: Vec<&str> = made["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["host"].as_str().unwrap())
            .collect();
        assert_eq!(hosts, ["index.crates.io", "static.crates.io", "github.com"]);
        assert_eq!(made["hosts"][0]["reason"], "registry");
        assert_eq!(made["hosts"][2]["reason"], "git_remote");
        assert_eq!(made["secrets"][0]["name"], "GIT_TOKEN");
        assert_eq!(made["git_remote"]["transport"], "ssh");
        assert_eq!(
            made["git_remote"]["https_url"],
            "https://github.com/o/r.git"
        );
        let text = fs::read_to_string(made["path"].as_str().unwrap()).unwrap();
        assert!(!text.contains("hunter2"));
        let policy = poet_sandbox_policy::parse(&text).unwrap();
        assert!(policy.network == poet_sandbox::NetworkSection::default());
    }

    #[test]
    fn a_vm_command_with_no_policy_reads_the_workspaces() {
        let place = place();
        let project = place.project.to_str().unwrap();
        let made = run(
            &place,
            &["--json", "policy", "init", "--workspace", project, "--init"],
            false,
        );
        let made: Json = serde_json::from_slice(&made.stdout).unwrap();
        // A policy that cannot be right shows that it is the one read.
        fs::write(made["path"].as_str().unwrap(), "memory_mib = 0\n").unwrap();
        let read = run(
            &place,
            &["--json", "vm", "run", "--workspace", project, "--", "true"],
            true,
        );
        assert_eq!(json_error(&read, 2), "policy_invalid");
        let session = run(&place, &["vm", "session", "--workspace", project], false);
        assert_eq!(session.status.code(), Some(2), "{}", stderr(&session));
    }

    #[test]
    fn toolchain_lock_with_no_policy_needs_a_workspace() {
        let place = place();
        let refused = run(&place, &["--json", "toolchain", "lock", "go@1.27.5"], false);
        assert_eq!(json_error(&refused, 2), "no_workspace");
    }
}

#[cfg(unix)]
#[test]
fn zero_config_run_auto_provisions_workspace_and_detects_toolchains() {
    let scratch = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(scratch.path()).unwrap();
    let project = home.join("repo");
    let subdir = project.join("src");
    fs::create_dir_all(project.join(".git")).unwrap();
    fs::create_dir_all(&subdir).unwrap();
    fs::write(project.join("Cargo.toml"), "[package]\nname = \"probe\"\n").unwrap();
    fs::write(project.join("go.mod"), "module example.com/probe\n").unwrap();
    fs::write(project.join("package.json"), "{\"name\":\"probe\"}\n").unwrap();
    fs::write(project.join(".python-version"), "3.13\n").unwrap();

    // Place ampoule in an isolated bin folder with no runner and no workroom CLI on PATH.
    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let ampoule_bin = bin.join("ampoule");
    fs::copy(env!("CARGO_BIN_EXE_poet-sandbox"), &ampoule_bin).unwrap();

    let run_in = |cwd: &Path, args: &[&str], stdin_text: Option<&str>| {
        let mut cmd = Command::new(&ampoule_bin);
        cmd.args(args)
            .current_dir(cwd)
            .env("HOME", &home)
            .env("PATH", &bin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin_text.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = {
            let mut spawned = None;
            for _ in 0..100 {
                match cmd.spawn() {
                    Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    other => {
                        spawned = Some(other.unwrap());
                        break;
                    }
                }
            }
            spawned.expect("the copy of the binary stayed busy")
        };
        if let Some(text) = stdin_text {
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }
        child.wait_with_output().unwrap()
    };

    let (expected_code, expected_exit) = if cfg!(all(target_os = "macos", target_arch = "aarch64"))
    {
        ("sandbox_unavailable", 1)
    } else {
        ("sandbox_unsupported", 2)
    };

    // Invalid inline grants fail before creating any workspace.
    let bad_host = run_in(
        &subdir,
        &["--json", "run", "--allow-host", "bad host", "--", "true"],
        None,
    );
    assert_eq!(json_error(&bad_host, 2), "policy_invalid");
    let bad_secret_wild = run_in(
        &subdir,
        &[
            "--json",
            "run",
            "--secret",
            "TOKEN=*.example.com",
            "--",
            "true",
        ],
        None,
    );
    assert_eq!(json_error(&bad_secret_wild, 2), "policy_invalid");
    let bad_secret_syntax = run_in(
        &subdir,
        &["--json", "run", "--secret", "MISSING_EQUALS", "--", "true"],
        None,
    );
    assert_eq!(json_error(&bad_secret_syntax, 2), "usage");
    assert!(
        !home.join(".chrysopoet/workspaces").exists(),
        "invalid grants must not create a workspace"
    );

    // Zero-config run from a subdirectory with invalid TOML on stdin: silently creates the
    // workspace at the Git root, ignores stdin as policy, and auto-detects all four toolchains.
    let first = run_in(
        &subdir,
        &[
            "--json",
            "run",
            "--allow-host",
            "api.example.com",
            "--secret",
            "API_KEY=api.example.com",
            "--",
            "true",
        ],
        Some("not = [valid policy toml"),
    );
    assert_eq!(
        first.status.code(),
        Some(expected_exit),
        "{}",
        stderr(&first)
    );
    assert!(first.stdout.is_empty());
    let err = stderr(&first);
    let first_err: Json = serde_json::from_str(err.lines().last().unwrap()).unwrap();
    assert_matches("error", &first_err);
    assert_eq!(first_err["error"]["code"], expected_code);
    assert!(err.contains("created workspace"), "{err}");
    assert!(err.contains("auto-detected toolchains:"), "{err}");
    for prefix in ["rust@", "go@", "node@", "python@"] {
        assert!(err.contains(prefix), "missing {prefix} in stderr: {err}");
    }

    // Verify workroom created the workspace at the Git root, not at `src/`.
    let located = poet_sandbox_data::Locations::at(home.clone(), home.clone())
        .workspace_of(&subdir)
        .expect("workspace must exist after zero-config run");
    assert_eq!(fs::canonicalize(&located.dir).unwrap(), project);

    // A second run reuses the workspace and respects `--no-detect`.
    let second = run_in(
        &subdir,
        &["--json", "run", "--no-detect", "--", "true"],
        None,
    );
    assert_eq!(json_error(&second, expected_exit), expected_code);
    let err = stderr(&second);
    assert!(!err.contains("created workspace"), "{err}");
    assert!(!err.contains("auto-detected toolchains:"), "{err}");
}

#[cfg(unix)]
#[test]
fn zero_config_diff_apply_discard_and_receipt_verify_match_schema() {
    let scratch = tempfile::tempdir().unwrap();
    let home = fs::canonicalize(scratch.path()).unwrap();
    let project = home.join("repo");
    let subdir = project.join("sub");
    fs::create_dir_all(&subdir).unwrap();
    fs::write(project.join("notes.txt"), "before\n").unwrap();

    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&project)
            .env("HOME", &home)
            .args([
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=t@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
    };
    git(&["init", "-q"]);
    git(&["add", "notes.txt"]);
    git(&["commit", "-q", "-m", "initial"]);

    // Initialize the workspace at the Git root so commands run from `sub/` resolve to `project`.
    poet_sandbox_data::Locations::at(home.clone(), home.clone())
        .locate_or_create_workspace(&project)
        .unwrap();

    let run_in = |cwd: &Path, args: &[&str], stdin_text: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"));
        cmd.args(args)
            .current_dir(cwd)
            .env("HOME", &home)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin_text.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().unwrap();
        if let Some(text) = stdin_text {
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }
        child.wait_with_output().unwrap()
    };

    let make_kept = |notes: &str, add_doc: bool| -> String {
        use poet_sandbox::Cloner;
        let kept = home.join(".chrysopoet/poet-sandbox/kept");
        let mut copy = poet_sandbox_clone::LayerCloner::new(home.join("copies"))
            .with_kept(&kept)
            .clone_workspace(&project)
            .unwrap();
        fs::write(copy.root().join("notes.txt"), notes).unwrap();
        if add_doc {
            fs::create_dir_all(copy.root().join("docs")).unwrap();
            fs::write(copy.root().join("docs/a.md"), "a\n").unwrap();
        }
        copy.keep().unwrap().to_string()
    };

    // With no kept copies, `ampoule diff` succeeds cleanly and matches `outputs.diff`.
    let empty_json = run_in(&subdir, &["--json", "diff"], None);
    assert!(empty_json.status.success(), "{}", stderr(&empty_json));
    let empty_doc: Json = serde_json::from_slice(&empty_json.stdout).unwrap();
    assert_matches("diff", &empty_doc);
    assert!(empty_doc["id"].is_null());
    assert_eq!(empty_doc["pending"], 0);
    assert!(empty_doc["patch"].is_null());
    let empty_text = run_in(&subdir, &["diff"], None);
    assert!(empty_text.status.success(), "{}", stderr(&empty_text));
    assert_eq!(stdout(&empty_text), "no pending changes\n");

    // Create a kept copy and inspect it from a subdirectory via `ampoule diff`.
    let first_id = make_kept("after\n", true);
    let diff_out = run_in(&subdir, &["--json", "diff"], None);
    assert!(diff_out.status.success(), "{}", stderr(&diff_out));
    let diff_doc: Json = serde_json::from_slice(&diff_out.stdout).unwrap();
    assert_matches("diff", &diff_doc);
    assert_eq!(diff_doc["id"], first_id.as_str());
    assert_eq!(diff_doc["pending"], 3);
    let patch = diff_doc["patch"].as_str().unwrap();
    assert!(patch.contains("+after"), "{patch}");
    assert!(patch.contains("+a"), "{patch}");

    let diff_stat = run_in(&subdir, &["--json", "diff", "--stat"], None);
    assert!(diff_stat.status.success(), "{}", stderr(&diff_stat));
    let stat_doc: Json = serde_json::from_slice(&diff_stat.stdout).unwrap();
    assert_matches("diff", &stat_doc);
    assert!(stat_doc["patch"].is_null());
    let stat_text = run_in(&subdir, &["diff", "--stat"], None);
    assert_eq!(stdout(&stat_text), "+ docs/\n+ docs/a.md\n~ notes.txt\n");

    let diff_one = run_in(&subdir, &["--json", "diff", "notes.txt"], None);
    let one_doc: Json = serde_json::from_slice(&diff_one.stdout).unwrap();
    assert_matches("diff", &one_doc);
    assert_eq!(one_doc["pending"], 1);

    // Preview + partial `ampoule apply` keeps the copy while `notes.txt` remains pending.
    let preview = run_in(&subdir, &["--json", "apply", "docs", "--dry-run"], None);
    assert!(preview.status.success(), "{}", stderr(&preview));
    let preview_doc: Json = serde_json::from_slice(&preview.stdout).unwrap();
    assert_matches("kept_preview", &preview_doc);
    assert!(!project.join("docs/a.md").exists());
    let preview_file = home.join("preview.json");
    fs::write(&preview_file, &preview.stdout).unwrap();

    let applied_docs = run_in(
        &subdir,
        &[
            "--json",
            "apply",
            "docs",
            "--expect",
            preview_file.to_str().unwrap(),
        ],
        None,
    );
    assert!(applied_docs.status.success(), "{}", stderr(&applied_docs));
    let applied_doc: Json = serde_json::from_slice(&applied_docs.stdout).unwrap();
    assert_matches("kept_apply", &applied_doc);
    assert_eq!(
        fs::read_to_string(project.join("docs/a.md")).unwrap(),
        "a\n"
    );
    assert_eq!(
        fs::read_to_string(project.join("notes.txt")).unwrap(),
        "before\n"
    );

    // Host change causes `ampoule apply` to refuse with exit 2 and keep host contents intact.
    fs::write(project.join("notes.txt"), "conflict\n").unwrap();
    let refused = run_in(&subdir, &["--json", "apply"], None);
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    let refused_doc: Json = serde_json::from_slice(&refused.stdout).unwrap();
    assert_matches("kept_apply", &refused_doc);
    assert_eq!(refused_doc["status"], "refused");
    assert_eq!(refused_doc["refused"][0]["code"], "workspace_changed");
    assert_eq!(
        fs::read_to_string(project.join("notes.txt")).unwrap(),
        "conflict\n"
    );

    // Named `ampoule discard` drops the conflicted change and cleans up the now-empty copy.
    let discarded = run_in(&subdir, &["--json", "discard", "notes.txt"], None);
    assert!(discarded.status.success(), "{}", stderr(&discarded));
    let discarded_doc: Json = serde_json::from_slice(&discarded.stdout).unwrap();
    assert_matches("kept_discard", &discarded_doc);
    let after_discard = run_in(&subdir, &["--json", "diff"], None);
    let after_doc: Json = serde_json::from_slice(&after_discard.stdout).unwrap();
    assert!(after_doc["id"].is_null());
    assert_eq!(after_doc["pending"], 0);

    // Explicit ID targeting with two copies: applying copy1 writes v1 and cleans up copy1 only.
    let copy1 = make_kept("v1\n", false);
    let copy2 = make_kept("v2\n", false);
    let explicit_diff = run_in(&subdir, &["--json", "diff", &copy1], None);
    let explicit_doc: Json = serde_json::from_slice(&explicit_diff.stdout).unwrap();
    assert_eq!(explicit_doc["id"], copy1.as_str());
    assert!(explicit_doc["patch"].as_str().unwrap().contains("+v1"));

    let applied_v1 = run_in(&subdir, &["--json", "apply", &copy1], None);
    assert!(applied_v1.status.success(), "{}", stderr(&applied_v1));
    assert_eq!(
        fs::read_to_string(project.join("notes.txt")).unwrap(),
        "v1\n"
    );

    // copy2 remains and has a conflict against v1; bulk discard skips (exit 2), named discard cleans up.
    let skipped = run_in(&subdir, &["--json", "discard"], None);
    assert_eq!(skipped.status.code(), Some(2), "{}", stderr(&skipped));
    let cleaned = run_in(&subdir, &["--json", "discard", &copy2, "notes.txt"], None);
    assert!(cleaned.status.success(), "{}", stderr(&cleaned));
    let final_diff = run_in(&subdir, &["--json", "diff"], None);
    let final_doc: Json = serde_json::from_slice(&final_diff.stdout).unwrap();
    assert!(final_doc["id"].is_null());

    // `outputs.run` documents (with kept ID or null) match schema and verify with `ampoule-receipt`.
    let mut run_doc = receipt::signed_document();
    run_doc["kept"] = serde_json::json!(first_id);
    assert_matches("run", &run_doc);
    let verified = poet_sandbox_receipt::verify(&run_doc).unwrap();
    assert!(!verified.public_key.is_empty());

    let mut run_doc_null = run_doc.clone();
    run_doc_null["kept"] = serde_json::Value::Null;
    assert_matches("run", &run_doc_null);

    // Tampered `outputs.run` document fails `ampoule receipt verify` with exit 3 before any keychain read.
    let mut tampered = run_doc;
    tampered["receipt"]["commands"][0]["exit"] = serde_json::json!({"code": 9});
    let verify_bad = run_in(
        &subdir,
        &["--json", "receipt", "verify"],
        Some(&tampered.to_string()),
    );
    assert_eq!(json_error(&verify_bad, 3), "receipt_invalid");
}

#[cfg(unix)]
#[test]
fn session_checkpoint_and_rewind_cli_match_schema() {
    use poet_sandbox::Cloner;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let project = tmp.path().join("repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(project.join("app.txt"), "hello\n").unwrap();
    fs::write(project.join("keep.txt"), "stay\n").unwrap();

    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&project)
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
    };
    git(&["init", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);

    let run_in = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .current_dir(&project)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // With no kept copy yet, `session checkpoints` returns an empty list matching schema.
    let empty_list = run_in(&["--json", "session", "checkpoints"]);
    assert!(empty_list.status.success(), "{}", stderr(&empty_list));
    let empty_doc: Json = serde_json::from_slice(&empty_list.stdout).unwrap();
    assert_matches("session_checkpoints", &empty_doc);
    assert!(empty_doc["id"].is_null());
    assert_eq!(empty_doc["checkpoints"].as_array().unwrap().len(), 0);

    // Invalid checkpoint names fail with `checkpoint_invalid` (exit 2).
    let bad_name = run_in(&["--json", "session", "checkpoint", "../escape"]);
    assert_eq!(json_error(&bad_name, 2), "checkpoint_invalid");

    // Create a kept copy representing an active agent session layer.
    let kept = home.join(".chrysopoet/poet-sandbox/kept");
    let mut copy = poet_sandbox_clone::LayerCloner::new(home.join("copies"))
        .with_kept(&kept)
        .clone_workspace(&project)
        .unwrap();
    let copy_id = copy.keep().unwrap().to_string();
    let upper = copy.root().to_path_buf();
    drop(copy);

    // Save `clean` checkpoint before any edits.
    let cp_clean = run_in(&["--json", "session", "checkpoint", "clean"]);
    assert!(cp_clean.status.success(), "{}", stderr(&cp_clean));
    let cp_clean_doc: Json = serde_json::from_slice(&cp_clean.stdout).unwrap();
    assert_matches("session_checkpoint", &cp_clean_doc);
    assert_eq!(cp_clean_doc["id"], copy_id.as_str());
    assert_eq!(cp_clean_doc["checkpoint"]["name"], "clean");
    assert_eq!(cp_clean_doc["checkpoint"]["pending"], 0);

    // Simulate step 1 bash writes and save `step1` checkpoint.
    fs::write(upper.join("app.txt"), "step1\n").unwrap();
    fs::write(upper.join("generated.txt"), "good\n").unwrap();
    let cp_step1 = run_in(&["--json", "session", "checkpoint", "step1"]);
    assert!(cp_step1.status.success(), "{}", stderr(&cp_step1));
    let cp_step1_doc: Json = serde_json::from_slice(&cp_step1.stdout).unwrap();
    assert_matches("session_checkpoint", &cp_step1_doc);
    assert_eq!(cp_step1_doc["checkpoint"]["pending"], 2);

    // Simulate destructive bash writes after `step1`: same-size overwrite, extra file, whiteout delete.
    fs::write(upper.join("app.txt"), "oops!\n").unwrap();
    fs::write(upper.join("junk.tmp"), "bad\n").unwrap();
    poet_sandbox_upper::write_whiteout(&upper.join("keep.txt")).unwrap();

    // `session checkpoints` lists both saved checkpoints in sorted order.
    let listed = run_in(&["--json", "session", "checkpoints"]);
    assert!(listed.status.success(), "{}", stderr(&listed));
    let listed_doc: Json = serde_json::from_slice(&listed.stdout).unwrap();
    assert_matches("session_checkpoints", &listed_doc);
    assert_eq!(listed_doc["id"], copy_id.as_str());
    let names: Vec<&str> = listed_doc["checkpoints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["clean", "step1"]);

    // Missing checkpoint fails with `checkpoint_unknown` (exit 2).
    let missing = run_in(&["--json", "session", "rewind", "does-not-exist"]);
    assert_eq!(json_error(&missing, 2), "checkpoint_unknown");

    // Rewind to `step1`: undoes destructive writes while keeping step1's changes intact.
    let rewound = run_in(&["--json", "session", "rewind", "step1"]);
    assert!(rewound.status.success(), "{}", stderr(&rewound));
    let rewound_doc: Json = serde_json::from_slice(&rewound.stdout).unwrap();
    assert_matches("session_rewind", &rewound_doc);
    assert_eq!(rewound_doc["checkpoint"]["name"], "step1");
    assert_eq!(rewound_doc["pending"], 2);
    assert_eq!(
        fs::read_to_string(upper.join("app.txt")).unwrap(),
        "step1\n"
    );
    assert!(!upper.join("junk.tmp").exists());
    assert!(!upper.join("keep.txt").exists());

    // `ampoule diff` and `ampoule apply` reflect the rewound state accurately.
    let diff = run_in(&["--json", "diff"]);
    assert!(diff.status.success(), "{}", stderr(&diff));
    let diff_doc: Json = serde_json::from_slice(&diff.stdout).unwrap();
    assert_matches("diff", &diff_doc);
    assert_eq!(diff_doc["pending"], 2);
    assert!(diff_doc["patch"].as_str().unwrap().contains("+step1"));

    // Rewinding to `clean` undoes everything; rewinding back to `step1` still works.
    let rewound_clean = run_in(&["--json", "session", "rewind", "clean"]);
    assert!(rewound_clean.status.success(), "{}", stderr(&rewound_clean));
    let rewound_clean_doc: Json = serde_json::from_slice(&rewound_clean.stdout).unwrap();
    assert_matches("session_rewind", &rewound_clean_doc);
    assert_eq!(rewound_clean_doc["pending"], 0);

    let rewound_again = run_in(&["--json", "session", "rewind", "step1"]);
    assert!(rewound_again.status.success(), "{}", stderr(&rewound_again));
    let applied = run_in(&["--json", "apply"]);
    assert!(applied.status.success(), "{}", stderr(&applied));
    assert_eq!(
        fs::read_to_string(project.join("app.txt")).unwrap(),
        "step1\n"
    );
    assert_eq!(
        fs::read_to_string(project.join("generated.txt")).unwrap(),
        "good\n"
    );
    assert_eq!(
        fs::read_to_string(project.join("keep.txt")).unwrap(),
        "stay\n"
    );
    assert!(!project.join("junk.tmp").exists());
}

#[cfg(unix)]
#[test]
fn fork_swarm_and_session_protocol_match_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let project = tmp.path().join("project");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&project).unwrap();

    let run_in = |args: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .current_dir(&project)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XDG_CONFIG_HOME", home.join("config"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // `ampoule swarm` refuses missing inputs or invalid hosts before creating any workspace.
    let no_inputs = run_in(&["--json", "swarm", "--", "sh", "-c", "cat"]);
    assert_eq!(json_error(&no_inputs, 2), "usage");
    let bad_file = run_in(&[
        "--json",
        "swarm",
        "--inputs-file",
        "/nonexistent/inputs.txt",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_file, 2), "usage");
    let bad_host = run_in(&[
        "--json",
        "swarm",
        "--input",
        "a",
        "--allow-host",
        "https://bad/url",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_host, 2), "policy_invalid");
    let bad_wave_zero = run_in(&[
        "--json",
        "swarm",
        "--input",
        "a",
        "--max-in-flight",
        "0",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_wave_zero, 2), "usage");
    let bad_cooldown = run_in(&[
        "--json",
        "swarm",
        "--input",
        "a",
        "--cooldown",
        "4ms",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_cooldown, 2), "usage");

    // `ampoule fork` refuses invalid priority or bad secret binding before creating any workspace.
    let bad_priority = run_in(&[
        "--json",
        "fork",
        "--call",
        "a",
        "--priority",
        "realtime",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_priority, 2), "usage");
    let bad_secret = run_in(&[
        "--json",
        "fork",
        "--call",
        "a",
        "--secret",
        "NO_EQUALS",
        "--",
        "sh",
        "-c",
        "cat",
    ]);
    assert_eq!(json_error(&bad_secret, 2), "usage");
    assert!(
        !home.join(".chrysopoet/workspaces").exists(),
        "invalid swarm/fork flags must fail before initializing workspace storage"
    );

    // `ampoule session run` refuses malformed or unknown explicit `--id`.
    let bad_id = run_in(&["--json", "session", "run", "--id", "not-hex", "--", "true"]);
    let bad_id_err = stderr(&bad_id);
    let last = bad_id_err.lines().last().unwrap();
    let parsed: Json = serde_json::from_str(last).unwrap();
    assert_matches("error", &parsed);
    assert_eq!(bad_id.status.code(), Some(2));
    assert_eq!(parsed["error"]["code"], "usage");

    let unknown_id = run_in(&[
        "--json",
        "session",
        "run",
        "--id",
        "0123456789abcdef0123456789abcdef",
        "--",
        "true",
    ]);
    let unknown_err = stderr(&unknown_id);
    let last = unknown_err.lines().last().unwrap();
    let parsed: Json = serde_json::from_str(last).unwrap();
    assert_matches("error", &parsed);
    assert_eq!(unknown_id.status.code(), Some(2));
    assert_eq!(parsed["error"]["code"], "kept_copy_unknown");

    // Validate `outputs.swarm`, `outputs.fork` (matched and missed), `input.vm_session_command`,
    // and `outputs.vm_session_event` against the published schema.
    let signed = receipt::signed_document();
    let digest = "a".repeat(64);
    let swarm_doc = serde_json::json!({
        "source_digest": digest,
        "kept_memory_bytes": 1048576,
        "writable": false,
        "elapsed_ms": 12,
        "clones": [
            {
                "index": 0,
                "input": "alpha",
                "outcome": signed["outcome"],
                "usage": signed["usage"],
                "changeset": signed["changeset"],
                "receipt": signed["receipt"],
                "signature": signed["signature"],
            },
            {
                "index": 1,
                "input": "beta",
                "error": {"code": "guest_lost", "message": "clone ended"},
            }
        ]
    });
    assert_matches("swarm", &swarm_doc);

    let fork_hit = serde_json::json!({
        "source_digest": digest,
        "kept_memory_bytes": 1048576,
        "writable": true,
        "fork": 1,
        "matched": true,
        "reason": null,
        "elapsed_ms": 9,
        "outcome": signed["outcome"],
        "usage": signed["usage"],
        "changeset": signed["changeset"],
        "receipt": signed["receipt"],
        "signature": signed["signature"],
    });
    assert_matches("fork", &fork_hit);

    let fork_miss = serde_json::json!({
        "source_digest": digest,
        "kept_memory_bytes": 1048576,
        "writable": false,
        "fork": 2,
        "matched": false,
        "reason": "call",
        "elapsed_ms": 4,
        "outcome": null,
        "usage": null,
        "changeset": null,
        "receipt": null,
        "signature": null,
    });
    assert_matches("fork", &fork_miss);

    // Every new `vm session` event variant matches `outputs.vm_session_event`.
    let events = [
        serde_json::json!({"event": "checkpointed", "name": "cp1", "made": 100, "pending": 2}),
        serde_json::json!({"event": "checkpoints", "checkpoints": [{"name": "cp1", "made": 100, "pending": 2}]}),
        serde_json::json!({"event": "rewound", "name": "cp1", "made": 100, "pending": 2}),
        serde_json::json!({"event": "kept", "digest": digest, "memory_bytes": 1048576, "writable": false}),
        serde_json::json!({"event": "swarm", "source_digest": digest, "clones": swarm_doc["clones"]}),
        serde_json::json!({"event": "forked", "fork": 1, "source_digest": digest}),
        serde_json::json!({
            "event": "adopted",
            "fork": 1,
            "matched": true,
            "reason": null,
            "outcome": signed["outcome"],
            "usage": signed["usage"],
            "changeset": signed["changeset"],
            "receipt": signed["receipt"],
            "signature": signed["signature"],
        }),
        serde_json::json!({
            "event": "adopted",
            "fork": 2,
            "matched": false,
            "reason": "stale",
            "outcome": null,
            "usage": null,
            "changeset": null,
            "receipt": null,
            "signature": null,
        }),
        serde_json::json!({"event": "forks_discarded", "forks": [1, 2]}),
        serde_json::json!({"event": "error", "line": 3, "error": {"code": "checkpoint_unknown", "message": "missing"}}),
    ];
    for event in &events {
        assert_matches("vm_session_event", event);
    }
}

#[cfg(unix)]
#[test]
fn exec_runs_compound_command_through_ampoule_hook_and_matches_schema() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@example.com"],
        &["config", "user.name", "Test"],
    ] {
        assert!(Command::new("git")
            .current_dir(&repo)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    fs::write(repo.join("README.md"), "hi\n").unwrap();
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["add", "README.md"])
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .current_dir(&repo)
        .args(["commit", "-q", "-m", "init"])
        .status()
        .unwrap()
        .success());

    let fake = tmp.path().join("fake-ampoule");
    fs::write(
        &fake,
        r#"#!/bin/sh
set -eu
if [ "$1" = "--json" ]; then shift; fi
case "$1 $2" in
  "policy path") printf '{"path":"/fake/policy.toml","exists":false}\n' ;;
  "seed list") printf '{"seeds":[]}\n' ;;
  "vm session")
    read -r _line
    printf '{"event":"output","command":0,"stream":"stdout","text":"from exec\\n"}\n'
    printf '{"event":"exited","command":0,"exit":{"code":0}}\n'
    printf '{"event":"finished","applied":false,"kept":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","policy_line":null,"changeset":{"added":[],"changed":[],"deleted":[]},"receipt":{"ignored":{"added":0,"changed":0,"deleted":0}},"signature":{"alg":"hybrid"}}\n'
    ;;
  "kept delete") printf '{"deleted":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}\n' ;;
  *) exit 2 ;;
esac
"#,
    )
    .unwrap();
    let mut perms = fs::metadata(&fake).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fake, perms).unwrap();

    let data_dir = tmp.path().join("data");
    let out = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
        .args([
            "--json",
            "exec",
            "--dir",
            repo.to_str().unwrap(),
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--no-seed",
            "--no-condense",
            "--",
            "echo hi && true",
        ])
        .env("POET_SANDBOX_HOOK_BIN", &fake)
        .env("POET_SANDBOX_HOOK_FILTER", "off")
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let value: Json = serde_json::from_slice(&out.stdout).unwrap();
    assert_matches("exec", &value);
    assert_eq!(value["exit_code"], 0);
}

/// Off Unix the VM sandbox and the native sandbox are not available yet (ADR p34v): a
/// command that needs one refuses with `sandbox_unsupported` and says so, before it reads any
/// argument. These run on Windows, under Wine in the crosscheck.
#[cfg(not(unix))]
mod off_unix {
    use super::*;

    fn refused(args: &[&str]) -> Json {
        let output = ampoule(args);
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        let error: Json = serde_json::from_str(stderr(&output).trim()).unwrap();
        assert_matches("error", &error);
        error
    }

    #[test]
    fn a_vm_command_refuses_with_sandbox_unsupported_and_says_why() {
        let error = refused(&["--json", "vm", "shell", "--workspace", "."]);
        assert_eq!(error["error"]["code"], "sandbox_unsupported");
        assert!(error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Unix only"));
    }

    #[test]
    fn a_toolchain_command_refuses_with_sandbox_unsupported() {
        let error = refused(&[
            "--json",
            "toolchain",
            "lock",
            "--policy",
            "ampoule.toml",
            "go",
        ]);
        assert_eq!(error["error"]["code"], "sandbox_unsupported");
    }

    #[test]
    fn top_level_run_refuses_with_sandbox_unsupported() {
        let error = refused(&["--json", "run", "--", "true"]);
        assert_eq!(error["error"]["code"], "sandbox_unsupported");
    }

    #[test]
    fn session_swarm_and_fork_refuse_with_sandbox_unsupported() {
        for args in [
            &["--json", "session", "checkpoints"][..],
            &["--json", "swarm", "--input", "a", "--", "true"],
            &["--json", "fork", "--call", "a", "--", "true"],
        ] {
            let error = refused(args);
            assert_eq!(error["error"]["code"], "sandbox_unsupported");
        }
    }
}

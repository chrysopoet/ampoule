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
    Command::new(env!("CARGO_BIN_EXE_ampoule"))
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

#[cfg(unix)]
mod runs {
    use super::*;

    /// The report of a `run` with `--json`, checked against its schema.
    fn report(args: &[&str]) -> (Json, Output) {
        let output = ampoule(args);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("JSON on standard output");
        assert_matches("run", &value);
        (value, output)
    }

    #[test]
    fn a_program_that_fails_is_reported_and_ampoule_succeeds() {
        let (value, _) = report(&["run", "--json", "--", "sh", "-c", "exit 3"]);
        assert_eq!(value["exit_code"], 3);
        assert_eq!(value["timed_out"], false);
        assert!(value["peak_memory_bytes"].as_u64().unwrap() > 0);
    }

    #[test]
    fn a_program_past_its_limit_is_stopped() {
        let (value, _) = report(&["--json", "run", "--timeout", "200ms", "--", "sleep", "30"]);
        assert_eq!(value["timed_out"], true);
        assert_eq!(value["exit_code"], Json::Null);
        assert!(value["elapsed_ms"].as_f64().unwrap() < 20_000.0);
    }

    #[test]
    fn with_json_the_programs_output_goes_to_standard_error() {
        let (value, output) = report(&["run", "--json", "--", "sh", "-c", "printf hello"]);
        assert_eq!(value["exit_code"], 0);
        assert!(stderr(&output).contains("hello"), "{}", stderr(&output));
        assert!(!stdout(&output).contains("hello"));
    }

    #[test]
    fn without_json_the_programs_output_is_ours_and_the_report_is_on_standard_error() {
        let output = ampoule(&["run", "--", "sh", "-c", "printf hello"]);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(stdout(&output), "hello");
        let report = stderr(&output);
        assert!(report.starts_with("ampoule: exit code 0"), "{report}");
        assert!(report.contains("peak memory"), "{report}");
    }

    #[test]
    fn a_missing_program_is_its_own_error() {
        let output = ampoule(&["run", "--json", "--", "ampoule-no-such-program-here"]);
        assert_eq!(json_error(&output, 1), "program_not_found");
        let text = ampoule(&["run", "--", "ampoule-no-such-program-here"]);
        assert!(
            stderr(&text).starts_with("ampoule: the program was not found"),
            "{}",
            stderr(&text)
        );
    }

    #[test]
    fn a_program_that_is_not_executable_is_its_own_error() {
        let dir = std::env::temp_dir().join(format!("ampoule-cli-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("script");
        fs::write(&file, "#!/bin/sh\nexit 0\n").unwrap();
        let output = ampoule(&["run", "--json", "--", file.to_str().unwrap()]);
        assert_eq!(json_error(&output, 1), "program_not_allowed");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_wrong_time_limit_is_a_usage_error_in_json_too() {
    let output = ampoule(&["--json", "run", "--timeout", "10", "--", "x"]);
    assert_eq!(json_error(&output, 2), "usage");
    let text = ampoule(&["run", "--timeout", "10", "--", "x"]);
    assert_eq!(text.status.code(), Some(2));
    assert!(stderr(&text).starts_with("ampoule: "), "{}", stderr(&text));
}

#[test]
fn a_run_without_a_program_is_a_usage_error() {
    let output = ampoule(&["--json", "run"]);
    assert_eq!(json_error(&output, 2), "usage");
}

#[test]
fn help_and_version_go_to_standard_output() {
    let help = ampoule(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("Start here:"));
    let version = ampoule(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("ampoule "));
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
    for output in ["run", "error"] {
        assert!(
            !document["outputs"][output].is_null(),
            "no schema for {output}"
        );
    }
    let codes = document["$defs"]["error"]["properties"]["error"]["properties"]["code"]["enum"]
        .as_array()
        .unwrap()
        .len();
    // Six of the command's own, then the sandbox's eleven (ADR 0011 adds `image_mismatch`), the
    // locations' three (ADR 0009) and the receipt's three (ADR 0019).
    assert_eq!(codes, 23);
}

/// `ampoule vm run` (ADR 0009, ADR 0022). The refusals need no machine; the real run is opt-in below.
mod vm {
    use super::*;

    /// A home of the test's own, with a repository `project` that has a `src` folder, and a policy
    /// whose image is not there, so a run stops after its workspace is found or made.
    struct FirstUse {
        _scratch: tempfile::TempDir,
        home: std::path::PathBuf,
        project: std::path::PathBuf,
        policy: std::path::PathBuf,
    }

    fn first_use() -> FirstUse {
        let scratch = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(scratch.path()).unwrap();
        let project = home.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join("src")).unwrap();
        let policy = home.join("policy.toml");
        fs::write(
            &policy,
            format!(
                "image_digest = \"{}\"\nmemory_mib = 512\ncpus = 2\n",
                "0".repeat(64)
            ),
        )
        .unwrap();
        FirstUse {
            _scratch: scratch,
            home,
            project,
            policy,
        }
    }

    impl FirstUse {
        /// `vm run` from `dir`, with the test's home; `answers` makes it a terminal fed by a pipe.
        fn run(&self, dir: &Path, extra: &[&str], answers: Option<&str>) -> Output {
            let mut args = vec!["--json", "vm", "run", "--workspace", dir.to_str().unwrap()];
            args.extend_from_slice(extra);
            args.extend_from_slice(&["--", "true"]);
            let mut command = Command::new(env!("CARGO_BIN_EXE_ampoule"));
            command
                .args(&args)
                .env("HOME", &self.home)
                .env_remove("AMPOULE_ASSUME_TERMINAL")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            match answers {
                Some(_) => {
                    command
                        .env("AMPOULE_ASSUME_TERMINAL", "1")
                        .stdin(Stdio::piped());
                }
                None => {
                    command.stdin(Stdio::null());
                }
            }
            let mut child = command.spawn().unwrap();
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

        fn workspaces(&self) -> Vec<workroom::Workspace> {
            use workroom::Registry;
            workroom_fs::FsRegistry::for_home(&self.home)
                .list()
                .unwrap()
        }
    }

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

    #[test]
    fn a_directory_outside_any_workspace_is_refused_as_no_workspace() {
        let first = first_use();
        let output = first.run(&first.project, &["--policy", first.policy()], None);
        assert_eq!(json_error(&output, 2), "no_workspace");
        let text = stderr(&output);
        assert!(
            text.contains("--init") && text.contains("workroom init"),
            "{text}"
        );
        assert!(first.workspaces().is_empty());
    }

    #[test]
    fn init_makes_the_proposed_workspace_and_says_so() {
        let first = first_use();
        let src = first.project.join("src");
        let output = first.run(&src, &["--init", "--policy", first.policy()], None);
        // The image is not there, so the run stops after its workspace is made.
        assert_eq!(last_error(&output, 1), "sandbox_unavailable");
        let made = first.workspaces();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].dir, first.project, "the repository root");
        assert!(
            stderr(&output).contains(&format!(
                "ampoule: created workspace 'project' for {}",
                first.project.display()
            )),
            "{}",
            stderr(&output)
        );
        let again = first.run(&src, &["--init", "--policy", first.policy()], None);
        assert!(!stderr(&again).contains("created workspace"));
        assert_eq!(first.workspaces().len(), 1);
    }

    #[test]
    fn on_a_terminal_workrooms_questions_are_asked_and_the_answer_is_made() {
        let first = first_use();
        let src = first.project.join("src");
        let output = first.run(&src, &["--policy", first.policy()], Some(".\nmine\n"));
        assert_eq!(last_error(&output, 1), "sandbox_unavailable");
        let text = stderr(&output);
        assert!(text.contains("Main directory ["), "{text}");
        assert!(text.contains("Workspace name [src]: "), "{text}");
        let made = first.workspaces();
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].dir, src);
        assert_eq!(made[0].name.as_str(), "mine");
    }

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

    /// A project, a workspace for it, the image and a policy, on a home folder of the test's own. The
    /// command runs with that home (`HOME`), so it finds the workspace and the image there.
    #[cfg(target_os = "macos")]
    struct Real {
        _scratch: tempfile::TempDir,
        home: PathBuf,
        project: PathBuf,
        policy: PathBuf,
    }

    #[cfg(target_os = "macos")]
    fn real() -> Real {
        use std::os::unix::fs::PermissionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(scratch.path()).unwrap();
        let project = home.join("project");
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::write(project.join("notes.txt"), "before").unwrap();
        // The workspace of the project, made with workroom's own library.
        let rooms = workroom::Workroom::new(
            workroom_fs::FsRegistry::for_home(&home),
            workroom_fs::FsDirectories,
            home.clone(),
        );
        rooms.create("anvil", &project, false).unwrap();
        // The image, cloned into the place the command looks for it, with its modes, which its
        // digest counts.
        let image_source = std::env::var("AMPOULE_TEST_IMAGE").expect("AMPOULE_TEST_IMAGE");
        let digest = Path::new(&image_source)
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let image = home
            .join(".chrysopoet/ampoule/images")
            .join(&digest)
            .join("rootfs");
        fs::create_dir_all(image.parent().unwrap()).unwrap();
        let cloned = Command::new("cp")
            .args(["-c", "-R", "-p"])
            .arg(&image_source)
            .arg(&image)
            .status()
            .unwrap();
        assert!(cloned.success());
        // The runner, signed with the hypervisor entitlement, as the runner needs.
        let runner = Path::new(env!("CARGO_BIN_EXE_ampoule")).with_file_name("ampoule-krun-runner");
        let entitlements =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../ampoule-krun/hypervisor.entitlements");
        let signed = Command::new("codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(&entitlements)
            .arg(&runner)
            .status()
            .unwrap();
        assert!(
            signed.success(),
            "the runner must be built: cargo build --workspace"
        );
        let policy = home.join("policy.toml");
        fs::write(
            &policy,
            format!("image_digest = \"{digest}\"\nmemory_mib = 512\ncpus = 2\n"),
        )
        .unwrap();
        fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
        Real {
            _scratch: scratch,
            home,
            project,
            policy,
        }
    }

    #[cfg(target_os = "macos")]
    impl Real {
        /// The image folder the command uses.
        fn image(&self) -> PathBuf {
            let images = self.home.join(".chrysopoet/ampoule/images");
            let digest = fs::read_dir(&images).unwrap().next().unwrap().unwrap();
            digest.path().join("rootfs")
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
            let mut command = Command::new(env!("CARGO_BIN_EXE_ampoule"));
            command
                .args(&args)
                .env("HOME", &self.home)
                .stdin(Stdio::null());
            command
        }
    }

    /// A real run through the command, on a Mac with libkrun, the image built by `image/build`, and
    /// the runner beside the binary.
    ///
    /// ```sh
    /// cargo build --workspace
    /// AMPOULE_TEST_IMAGE=~/.chrysopoet/ampoule/images/<digest>/rootfs cargo test -p ampoule-cli -- --ignored --test-threads 1
    /// ```
    ///
    /// One thread: each test signs the runner, and two signings of one file at once fail.
    #[test]
    #[ignore = "needs libkrun, the image and the hypervisor entitlement"]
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
        assert_eq!(value["applied"], Json::Bool(false));
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
        // Its signature verifies, with this user's key (ADR 0019).
        let mut verify = Command::new(env!("CARGO_BIN_EXE_ampoule"))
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

    /// A command cannot change the image: what it writes outside its grants is lost with the run,
    /// and the next run starts from the same image (ADR 0004, ADR 0011).
    #[test]
    #[ignore = "needs libkrun, the image and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_command_cannot_change_the_image() {
        let real = real();
        let image = real.image();
        let output = real
            .command(
                &[],
                &["sh", "-c", "echo evil > /etc/evil; rm -f /bin/ls; echo ok"],
            )
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(
            !image.join("etc/evil").exists(),
            "the guest wrote to the image"
        );
        // A link to `/bin/busybox`, which is not on the host: look at the link, not its target.
        assert!(
            fs::symlink_metadata(image.join("bin/ls")).is_ok(),
            "the guest deleted from the image"
        );
        let output = real
            .command(&[], &["sh", "-c", "test ! -e /etc/evil && test -e /bin/ls"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).expect("the run's JSON");
        assert_eq!(value["outcome"]["exit"], serde_json::json!({"code": 0}));
    }

    /// `--timeout` stops a command that runs past it and reports it. Its partial changes are recorded
    /// in the receipt, and the project is unchanged, since the run was not asked to apply them.
    #[test]
    #[ignore = "needs libkrun, the image and the hypervisor entitlement"]
    #[cfg(target_os = "macos")]
    fn a_command_past_its_timeout_is_stopped_and_reported_and_changes_nothing() {
        let real = real();
        let started = std::time::Instant::now();
        let output = real
            .command(
                &["--timeout", "2s"],
                &["sh", "-c", "echo x > /work/notes.txt; sleep 60"],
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
        assert_eq!(value["applied"], Json::Bool(false));
        assert_eq!(
            value["changeset"]["changed"],
            serde_json::json!(["notes.txt"])
        );
        assert_eq!(
            fs::read_to_string(real.project.join("notes.txt")).unwrap(),
            "before"
        );
    }

    /// Ctrl-C (SIGINT) during a long command stops it, exits 130, and leaves the project unchanged.
    #[test]
    #[ignore = "needs libkrun, the image and the hypervisor entitlement"]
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
}

/// `ampoule native run` (ADR 0017, ADR 0022).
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
        assert!(Command::new("chmod")
            .arg("755")
            .arg(folder.join("run"))
            .status()
            .unwrap()
            .success());
        fs::write(dir.join("model"), "words").unwrap();
        (
            folder.display().to_string(),
            format!("model={}", dir.join("model").display()),
        )
    }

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
        let output = Command::new(env!("CARGO_BIN_EXE_ampoule"))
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
    /// be withheld, and the JSON says `enforced: false` (ADR 0022). It needs the helper beside the binary (`cargo build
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

/// `ampoule receipt` (ADR 0019): a receipt signed with the user's key verifies; a changed one exits 3.
mod receipt {
    use super::*;

    fn with_home(home: &Path, args: &[&str], input: Option<&str>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ampoule"));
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

    /// A run's document signed with the key in `home`, as `vm run --json` would print it.
    fn signed_document(home: &Path) -> Json {
        let key = ampoule_receipt::ReceiptKey::load_or_create(
            &home.join(".chrysopoet/ampoule/keys/receipt.key"),
        )
        .unwrap();
        let receipt = serde_json::json!({
            "image_digest": "a".repeat(64), "grants": [], "hosts": [], "bindings": [], "decisions": [],
            "changeset": {"added": [], "changed": [], "deleted": []},
            "checks": {"build": "ampoule-agent 0.1.0", "interfaces": [], "mounts": []},
            "exit": {"code": 0},
        });
        serde_json::json!({
            "outcome": {"exit": {"code": 0}, "stdout": "", "stderr": "", "truncated": false},
            "changeset": receipt["changeset"].clone(),
            "signature": key.sign(&receipt).unwrap(),
            "receipt": receipt,
            "applied": false,
        })
    }

    #[test]
    fn the_key_is_shown_and_matches_its_schema() {
        let home = tempfile::tempdir().unwrap();
        let output = with_home(home.path(), &["--json", "receipt", "key"], None);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("receipt_key", &value);
    }

    #[test]
    fn a_signed_document_verifies_and_a_changed_one_exits_3() {
        let home = tempfile::tempdir().unwrap();
        let document = signed_document(home.path());
        assert_matches("vm_run", &document);
        let output = with_home(
            home.path(),
            &["--json", "receipt", "verify"],
            Some(&document.to_string()),
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let value: Json = serde_json::from_slice(&output.stdout).unwrap();
        assert_matches("receipt_verify", &value);
        assert_eq!(value["this_users_key"], true);

        let mut changed = document.clone();
        changed["receipt"]["exit"] = serde_json::json!({"code": 1});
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
}

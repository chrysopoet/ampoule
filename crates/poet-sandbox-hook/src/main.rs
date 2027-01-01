//! The `poet-sandbox-hook` command: coding-agent PreToolUse hook, compound shell runner with
//! automatic multi-language read-only build seeds, hook installer and MCP stdio server.

use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use poet_sandbox_hook::host::System;
use poet_sandbox_hook::install::{plan_install, plan_uninstall, InstallPlan};
use poet_sandbox_hook::mcp::{serve, McpConfig};
use poet_sandbox_hook::{
    decide, default_data_dir, find_program, hook_answer, join_command_args, parse_hook_input,
    report_json, report_text, resolve_command_target, resolve_leading_cd, run, schema, Config,
    Error, RunRequest, Stream, TargetResolution, Verdict, CONFIG_FILE, EXIT_SANDBOX_FAILED,
};
use serde_json::json;

const HELP: &str = "\
Routes coding-agent builds, tests and compound shell commands into poet-sandbox's Linux VM sandbox,
with automatic read-only build seeds (Rust, Go, Node, Python) and reviewable patch output.

Usage: poet-sandbox-hook <COMMAND>

Commands:
  hook [--config FILE] [--default-config FILE] [--then PROGRAM ARGS...]
      Coding-agent PreToolUse hook for Bash and camelCase `run_command` tools. Reads hook JSON on
      stdin. Claims matching simple or compound shell commands (&&, |, ;, redirects, cd) inside
      Git repositories and rewrites them to `poet-sandbox-hook run` with allow. Unclaimed commands pass
      to `--then` or untouched (`{}` for camelCase payloads).
      [config: --config, POET_SANDBOX_HOOK_CONFIG, .poet-sandbox/hook.toml, --default-config]
  run [--dir DIR] [--allow-host HOST]... [--no-seed] [--no-condense] [--require-policy] [--json] -- COMMAND...
      Runs a simple or compound shell command via `sh -c` in an isolated poet-sandbox VM session over
      the Git repository of DIR (default: current directory). Automatically mounts read-only build
      seeds for Rust, Go, Node and Python, pipes output through poet-filter when on PATH, and returns
      reviewable writes as a git patch. Exit 125 on sandbox/runner errors.
  install [--settings FILE] [--config FILE] [--project DIR] [--then PROGRAM ARGS...] [--dry-run] [--json]
      Installs `poet-sandbox-hook hook` as a Bash PreToolUse hook in an agent's JSON settings file and
      writes a default `.poet-sandbox/hook.toml` if missing. Preserves all unrelated settings and hooks.
  uninstall [--settings FILE] [--project DIR] [--dry-run] [--json]
      Removes `poet-sandbox-hook` (and legacy `ampoule-hook`) entries from an agent's JSON settings file.
  mcp [--dir DIR] [--no-seed] [--no-condense]
      Runs a Model Context Protocol (MCP) JSON-RPC 2.0 stdio server exposing `sandbox_exec`,
      `sandbox_status` and `sandbox_read_patch` for local and remote coding agents.
  schema
      Prints the JSON Schema of config, hook protocol, run output, install output, MCP tools and
      every error code.

Settings: POET_SANDBOX_HOOK_BIN (default: poet-sandbox on PATH),
POET_SANDBOX_HOOK_FILTER (default: poet-filter on PATH; `off` to disable).

Start here:
  poet-sandbox-hook install --settings .agent/settings.json --dry-run
  poet-sandbox-hook run -- \"cd crates/foo && cargo test | tail -n 20\"
  poet-sandbox-hook mcp
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asks_help = |rest: &[String]| {
        rest.iter()
            .take_while(|a| *a != "--")
            .any(|a| a == "-h" || a == "--help")
    };
    match args.first().map(String::as_str) {
        Some("hook" | "run" | "install" | "uninstall" | "mcp" | "schema")
            if asks_help(&args[1..]) =>
        {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("hook") => hook_command(&args[1..]),
        Some("run") => run_command(&args[1..]),
        Some("install") => install_command(&args[1..]),
        Some("uninstall") => uninstall_command(&args[1..]),
        Some("mcp") => mcp_command(&args[1..]),
        Some("schema") => {
            println!(
                "{}",
                serde_json::to_string_pretty(&schema()).expect("schema is JSON")
            );
            ExitCode::SUCCESS
        }
        Some("-h" | "--help") => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("-V" | "--version") => {
            println!("poet-sandbox-hook {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(other) => usage(&format!(
            "unknown command `{other}`; run `poet-sandbox-hook --help`"
        )),
        None => usage("a command is needed; run `poet-sandbox-hook --help`"),
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!("poet-sandbox-hook: {message}");
    ExitCode::from(2)
}

fn sibling_sandbox() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let direct = exe.with_file_name("poet-sandbox");
    if direct.is_file() {
        return Some(direct);
    }
    let real = std::fs::canonicalize(&exe).ok()?;
    let real_direct = real.with_file_name("poet-sandbox");
    real_direct.is_file().then_some(real_direct)
}

fn system() -> System {
    let sandbox = std::env::var_os("POET_SANDBOX_HOOK_BIN")
        .filter(|v| !v.is_empty() && v != "off")
        .map(PathBuf::from)
        .or_else(sibling_sandbox)
        .or_else(|| find_program(&[], "poet-sandbox"))
        .unwrap_or_else(|| PathBuf::from("poet-sandbox"));
    System {
        sandbox,
        condenser: find_program(&["POET_SANDBOX_HOOK_FILTER"], "poet-filter")
            .or_else(|| find_program(&[], "condenser")),
    }
}

fn data_dir() -> Result<PathBuf, Error> {
    default_data_dir()
}

fn find_repo_config(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(current) = dir {
        let primary = current.join(CONFIG_FILE);
        if primary.is_file() {
            return Some(primary);
        }
        if current.join(".git").exists() {
            break;
        }
        dir = current.parent();
    }
    None
}

fn is_camel_case_input(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.as_object().map(|o| o.contains_key("toolCall")))
        .unwrap_or(false)
}

fn hook_command(args: &[String]) -> ExitCode {
    let mut config_path = std::env::var_os("POET_SANDBOX_HOOK_CONFIG").map(PathBuf::from);
    let mut default_config_path: Option<PathBuf> = None;
    let mut then: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => match args.get(i + 1) {
                Some(v) => {
                    config_path = Some(PathBuf::from(v));
                    i += 1;
                }
                None => return usage("--config needs a file"),
            },
            "--default-config" => match args.get(i + 1) {
                Some(v) => {
                    default_config_path = Some(PathBuf::from(v));
                    i += 1;
                }
                None => return usage("--default-config needs a file"),
            },
            "--then" => {
                then = args[i + 1..].to_vec();
                if then.is_empty() {
                    return usage("--then needs a program");
                }
                break;
            }
            other => return usage(&format!("unknown argument `{other}` of hook")),
        }
        i += 1;
    }
    let mut input = String::new();
    if let Err(e) = io::stdin().read_to_string(&mut input) {
        eprintln!("poet-sandbox-hook: the hook's input could not be read: {e}");
        return ExitCode::from(1);
    }
    let call = match parse_hook_input(&input) {
        Ok(call) => call,
        Err(e) => {
            eprintln!("poet-sandbox-hook: {e}");
            return ExitCode::from(1);
        }
    };
    let sys = system();
    let original_cwd = call.as_ref().map(|c| c.cwd.clone());
    let call = call.map(|mut c| {
        let (resolved_cwd, resolved_cmd) = resolve_leading_cd(&sys, &c.cwd, &c.command);
        c.cwd = resolved_cwd;
        c.command = resolved_cmd;
        c
    });
    let target_dir =
        call.as_ref()
            .and_then(|c| match resolve_command_target(&sys, &c.cwd, &c.command) {
                TargetResolution::Single { dir, .. } => Some(dir),
                _ => None,
            });
    let config_path = config_path
        .or_else(|| target_dir.as_deref().and_then(find_repo_config))
        .or_else(|| call.as_ref().and_then(|c| find_repo_config(&c.cwd)))
        .or_else(|| {
            std::env::var_os("POET_SANDBOX_PROJECT_DIR")
                .or_else(|| std::env::var_os("CLAUDE_PROJECT_DIR"))
                .and_then(|d| find_repo_config(Path::new(&d)))
        })
        .or_else(|| original_cwd.as_deref().and_then(find_repo_config))
        .or(default_config_path);
    let config = match config_path.as_deref().map(read_config).transpose() {
        Ok(c) => c.flatten().unwrap_or_default(),
        Err(e) => {
            eprintln!("poet-sandbox-hook: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(call) = call {
        if let Verdict::Claim { kind, .. } = decide(&config, &call, &sys) {
            let exe =
                std::env::current_exe().unwrap_or_else(|_| PathBuf::from("poet-sandbox-hook"));
            println!("{}", hook_answer(&call, &exe, &kind));
            return ExitCode::SUCCESS;
        }
    }
    if then.is_empty() {
        if is_camel_case_input(&input) {
            println!("{{}}");
        }
        return ExitCode::SUCCESS;
    }
    next_hook(&then, &input)
}

fn read_config(path: &Path) -> Result<Option<Config>, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => Config::parse(&path.display().to_string(), &text).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::ConfigInvalid {
            path: path.display().to_string(),
            detail: e.to_string(),
        }),
    }
}

fn next_hook(then: &[String], input: &str) -> ExitCode {
    let child = Command::new(&then[0])
        .args(&then[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "poet-sandbox-hook: the next hook `{}` could not be started: {e}",
                then[0]
            );
            return ExitCode::from(1);
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    match child.wait() {
        Ok(status) => ExitCode::from(status.code().unwrap_or(1).clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("poet-sandbox-hook: the next hook could not be waited for: {e}");
            ExitCode::from(1)
        }
    }
}

fn run_command(args: &[String]) -> ExitCode {
    let json = args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--json");
    let fail = |e: Error| {
        let code = if matches!(e, Error::Usage(_) | Error::ConfigInvalid { .. }) {
            2
        } else {
            EXIT_SANDBOX_FAILED as u8
        };
        if json {
            eprintln!(
                "{}",
                json!({"error": {"code": e.code(), "message": e.to_string()}})
            );
        } else {
            eprintln!("poet-sandbox-hook: {e}");
        }
        ExitCode::from(code)
    };
    let mut dir = None;
    let mut allow_hosts = Vec::new();
    let mut use_seeds = true;
    let mut no_condense = false;
    let mut require_policy = false;
    let mut command = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {}
            "--no-seed" => use_seeds = false,
            "--no-condense" => no_condense = true,
            "--require-policy" => require_policy = true,
            "--dir" => match args.get(i + 1) {
                Some(v) => {
                    dir = Some(PathBuf::from(v));
                    i += 1;
                }
                None => return fail(Error::Usage("--dir needs a folder".into())),
            },
            "--allow-host" => match args.get(i + 1) {
                Some(v) => {
                    allow_hosts.push(v.clone());
                    i += 1;
                }
                None => return fail(Error::Usage("--allow-host needs a host".into())),
            },
            "--" => {
                let tail = &args[i + 1..];
                if tail.is_empty() {
                    return fail(Error::Usage("a command line is needed after --".into()));
                }
                command = Some(join_command_args(tail));
                break;
            }
            other => return fail(Error::Usage(format!("unknown argument `{other}` of run"))),
        }
        i += 1;
    }
    let Some(command) = command else {
        return fail(Error::Usage("a command line is needed after --".into()));
    };
    let dir = match dir
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
    {
        Ok(d) => d,
        Err(e) => return fail(Error::Usage(format!("the folder cannot be used: {e}"))),
    };
    let data_dir = match data_dir() {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let system = system();
    let request = RunRequest {
        dir,
        command,
        data_dir,
        condense: !json && !no_condense && system.condenser.is_some(),
        use_seeds,
        allow_hosts,
        zero_config: !require_policy,
    };
    let report = run(&system, &request, &mut |stream, text| {
        if json || stream == Stream::Stderr {
            eprint!("{text}");
        } else {
            print!("{text}");
            let _ = io::stdout().flush();
        }
    });
    match report {
        Ok(report) => {
            if let Some(text) = &report.condensed {
                print!("{text}");
            }
            if json {
                println!("{}", report_json(&report));
            } else {
                eprintln!("{}", report_text(&report));
            }
            ExitCode::from(report.exit.code().clamp(0, 255) as u8)
        }
        Err(e) => fail(e),
    }
}

fn install_command(args: &[String]) -> ExitCode {
    let as_json = args.iter().any(|a| a == "--json");
    let mut settings_path = None;
    let mut config_path = None;
    let mut project = None;
    let mut then_cmd = Vec::new();
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" => dry_run = true,
            "--json" => {}
            "--settings" => match args.get(i + 1) {
                Some(v) => {
                    settings_path = Some(PathBuf::from(v));
                    i += 1;
                }
                None => {
                    return report_install_error(
                        as_json,
                        Error::Usage("--settings needs a file".into()),
                    )
                }
            },
            "--config" => match args.get(i + 1) {
                Some(v) => {
                    config_path = Some(PathBuf::from(v));
                    i += 1;
                }
                None => {
                    return report_install_error(
                        as_json,
                        Error::Usage("--config needs a file".into()),
                    )
                }
            },
            "--project" => match args.get(i + 1) {
                Some(v) => {
                    project = Some(PathBuf::from(v));
                    i += 1;
                }
                None => {
                    return report_install_error(
                        as_json,
                        Error::Usage("--project needs a folder".into()),
                    )
                }
            },
            "--then" => {
                then_cmd = args[i + 1..].to_vec();
                if then_cmd.is_empty() {
                    return report_install_error(
                        as_json,
                        Error::Usage("--then needs a program".into()),
                    );
                }
                break;
            }
            other => {
                return report_install_error(
                    as_json,
                    Error::Usage(format!("unknown argument `{other}` of install")),
                )
            }
        }
        i += 1;
    }
    let project = match project
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
    {
        Ok(d) => d,
        Err(e) => {
            return report_install_error(
                as_json,
                Error::Usage(format!("the project folder cannot be used: {e}")),
            )
        }
    };
    let settings_path =
        settings_path.unwrap_or_else(|| project.join(".claude").join("settings.local.json"));
    let config_path = config_path.unwrap_or_else(|| project.join(CONFIG_FILE));
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("poet-sandbox-hook"));
    let existing_settings = match read_optional_string(&settings_path) {
        Ok(s) => s,
        Err(e) => return report_install_error(as_json, e),
    };
    let existing_config = match read_optional_string(&config_path) {
        Ok(s) => s,
        Err(e) => return report_install_error(as_json, e),
    };
    let plan = InstallPlan {
        settings_path,
        config_path,
        exe_path,
        then_cmd,
        commands: Vec::new(),
    };
    let outcome = match plan_install(
        &plan,
        existing_settings.as_deref(),
        existing_config.as_deref(),
    ) {
        Ok(o) => o,
        Err(e) => return report_install_error(as_json, e),
    };
    if !dry_run {
        if let Err(e) =
            write_file_creating_parents(&outcome.settings_path, &outcome.settings_content)
        {
            return report_install_error(as_json, e);
        }
        if let (Some(cfg_path), Some(cfg_body)) = (&outcome.config_path, &outcome.config_content) {
            if let Err(e) = write_file_creating_parents(cfg_path, cfg_body) {
                return report_install_error(as_json, e);
            }
        }
    }
    emit_install_outcome(&outcome, dry_run, as_json);
    ExitCode::SUCCESS
}

fn uninstall_command(args: &[String]) -> ExitCode {
    let as_json = args.iter().any(|a| a == "--json");
    let mut settings_path = None;
    let mut project = None;
    let mut dry_run = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dry-run" => dry_run = true,
            "--json" => {}
            "--settings" => match args.get(i + 1) {
                Some(v) => {
                    settings_path = Some(PathBuf::from(v));
                    i += 1;
                }
                None => {
                    return report_install_error(
                        as_json,
                        Error::Usage("--settings needs a file".into()),
                    )
                }
            },
            "--project" => match args.get(i + 1) {
                Some(v) => {
                    project = Some(PathBuf::from(v));
                    i += 1;
                }
                None => {
                    return report_install_error(
                        as_json,
                        Error::Usage("--project needs a folder".into()),
                    )
                }
            },
            other => {
                return report_install_error(
                    as_json,
                    Error::Usage(format!("unknown argument `{other}` of uninstall")),
                )
            }
        }
        i += 1;
    }
    let project = match project
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
    {
        Ok(d) => d,
        Err(e) => {
            return report_install_error(
                as_json,
                Error::Usage(format!("the project folder cannot be used: {e}")),
            )
        }
    };
    let settings_path =
        settings_path.unwrap_or_else(|| project.join(".claude").join("settings.local.json"));
    let existing_settings = match read_optional_string(&settings_path) {
        Ok(s) => s,
        Err(e) => return report_install_error(as_json, e),
    };
    let outcome = match plan_uninstall(&settings_path, existing_settings.as_deref()) {
        Ok(o) => o,
        Err(e) => return report_install_error(as_json, e),
    };
    if !dry_run && outcome.settings_changed {
        if let Err(e) =
            write_file_creating_parents(&outcome.settings_path, &outcome.settings_content)
        {
            return report_install_error(as_json, e);
        }
    }
    emit_install_outcome(&outcome, dry_run, as_json);
    ExitCode::SUCCESS
}

fn mcp_command(args: &[String]) -> ExitCode {
    let mut dir = None;
    let mut use_seeds = true;
    let mut no_condense = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--no-seed" => use_seeds = false,
            "--no-condense" => no_condense = true,
            "--dir" => match args.get(i + 1) {
                Some(v) => {
                    dir = Some(PathBuf::from(v));
                    i += 1;
                }
                None => return usage("--dir needs a folder"),
            },
            other => return usage(&format!("unknown argument `{other}` of mcp")),
        }
        i += 1;
    }
    let default_dir = match dir
        .map_or_else(std::env::current_dir, Ok)
        .and_then(std::fs::canonicalize)
    {
        Ok(d) => d,
        Err(e) => return usage(&format!("the folder cannot be used: {e}")),
    };
    let data_dir = match data_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("poet-sandbox-hook: {e}");
            return ExitCode::from(1);
        }
    };
    let system = system();
    let config = McpConfig {
        default_dir,
        data_dir,
        use_seeds,
        condense: !no_condense && system.condenser.is_some(),
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    if let Err(e) = serve(&system, &config, &mut reader, &mut writer) {
        eprintln!("poet-sandbox-hook: mcp server failed: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn read_optional_string(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        }),
    }
}

fn write_file_creating_parents(path: &Path, content: &str) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::Io {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    std::fs::write(path, content).map_err(|e| Error::Io {
        path: path.display().to_string(),
        detail: e.to_string(),
    })
}

fn report_install_error(as_json: bool, error: Error) -> ExitCode {
    let code = if matches!(error, Error::Usage(_) | Error::ConfigInvalid { .. }) {
        2
    } else {
        1
    };
    if as_json {
        eprintln!(
            "{}",
            json!({"error": {"code": error.code(), "message": error.to_string()}})
        );
    } else {
        eprintln!("poet-sandbox-hook: {error}");
    }
    ExitCode::from(code)
}

fn emit_install_outcome(
    outcome: &poet_sandbox_hook::install::InstallOutcome,
    dry_run: bool,
    as_json: bool,
) {
    if as_json {
        println!(
            "{}",
            json!({
                "settings_path": outcome.settings_path.display().to_string(),
                "settings_changed": outcome.settings_changed,
                "installed": outcome.installed,
                "dry_run": dry_run,
                "hook_command": outcome.hook_command,
                "config_path": outcome.config_path.as_ref().map(|p| p.display().to_string()),
                "config_created": outcome.config_content.is_some(),
            })
        );
        return;
    }
    let verb = if dry_run {
        if outcome.installed {
            "would install"
        } else {
            "would remove"
        }
    } else if outcome.installed {
        "installed"
    } else {
        "removed"
    };
    println!(
        "poet-sandbox-hook: {verb} PreToolUse Bash hook in {}",
        outcome.settings_path.display()
    );
    if let (Some(cfg), Some(_)) = (&outcome.config_path, &outcome.config_content) {
        let cfg_verb = if dry_run { "would create" } else { "created" };
        println!(
            "poet-sandbox-hook: {cfg_verb} default config {}",
            cfg.display()
        );
    }
}

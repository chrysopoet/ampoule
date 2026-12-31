//! Coding-agent integration for poet-sandbox (ADR xrt9): PreToolUse hook, compound shell execution,
//! automatic read-only build seeds for Rust, Go, Node and Python, hook installer and MCP stdio
//! server.
//!
//! All domain rules operate through [`Host`] so hook classification, multi-language seeding, patch
//! filtering, installation and MCP JSON-RPC handling are tested deterministically with a fake host.
#![warn(missing_docs)]

pub mod host;
pub mod install;
pub mod mcp;
pub mod seed;
pub mod shell;

use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};

pub use shell::{join_command_args, shell_quote};

/// Default data directory (`$HOME/.chrysopoet/poet-sandbox-hook`) storing patches, receipts and seed
/// failure markers.
pub fn default_data_dir() -> Result<PathBuf, Error> {
    let home = std::env::var_os("HOME").ok_or_else(|| Error::Usage("HOME is not set".into()))?;
    Ok(PathBuf::from(home)
        .join(".chrysopoet")
        .join("poet-sandbox-hook"))
}

/// Resolves an optional helper binary from environment variables (returning `None` if set to
/// `"off"`) or falls back to locating `name` on `PATH`.
pub fn find_program(variables: &[&str], name: &str) -> Option<PathBuf> {
    for variable in variables {
        if let Some(v) = std::env::var_os(variable) {
            if v == "off" {
                return None;
            }
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    })
}

/// Default configuration file path relative to a project root.
pub const CONFIG_FILE: &str = ".poet-sandbox/hook.toml";

/// Legacy configuration file path checked as a fallback when [`CONFIG_FILE`] is absent.
pub const LEGACY_CONFIG_FILE: &str = ".ampoule/hook.toml";

/// Exit code when the sandbox runner failed around the command (usage, no repository, no policy,
/// poet-sandbox unavailable or sandbox failure).
pub const EXIT_SANDBOX_FAILED: i32 = 125;
/// Exit code when the command could not be started inside the guest.
pub const EXIT_NOT_STARTED: i32 = 126;
/// Exit code when the command reached its time limit or was interrupted.
pub const EXIT_TIMED_OUT: i32 = 124;

/// A stable domain error identified by [`Error::code`], never by its display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Invalid CLI arguments or request parameters.
    Usage(String),
    /// The hook configuration or settings file could not be read or parsed.
    ConfigInvalid {
        /// Path to the file.
        path: String,
        /// Why it is invalid.
        detail: String,
    },
    /// The PreToolUse hook's stdin JSON is malformed.
    HookInputInvalid(String),
    /// The working directory is not inside a Git repository.
    NotARepository {
        /// The folder checked.
        dir: String,
    },
    /// The repository has no workspace (only returned when zero-config mode is disabled).
    NoWorkspace {
        /// The repository root.
        root: String,
    },
    /// The workspace has no poet-sandbox policy (only returned when zero-config mode is disabled).
    NoPolicy {
        /// Expected policy file path.
        path: String,
    },
    /// The `poet-sandbox` binary was not found or could not be spawned.
    PoetSandboxUnavailable(String),
    /// `poet-sandbox` reported a failure or produced unexpected output.
    SandboxFailed {
        /// Sandbox error code, when present.
        code: Option<String>,
        /// Human-readable detail.
        detail: String,
    },
    /// A local file operation failed.
    Io {
        /// Path involved.
        path: String,
        /// Human-readable detail.
        detail: String,
    },
}

impl Error {
    /// All stable error codes this crate can return.
    pub const CODES: &'static [&'static str] = &[
        "usage",
        "config_invalid",
        "hook_input_invalid",
        "not_a_repository",
        "no_workspace",
        "no_policy",
        "poet_sandbox_unavailable",
        "sandbox_failed",
        "io",
    ];

    /// Constant error code matched by scripts and schemas.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Usage(_) => "usage",
            Error::ConfigInvalid { .. } => "config_invalid",
            Error::HookInputInvalid(_) => "hook_input_invalid",
            Error::NotARepository { .. } => "not_a_repository",
            Error::NoWorkspace { .. } => "no_workspace",
            Error::NoPolicy { .. } => "no_policy",
            Error::PoetSandboxUnavailable(_) => "poet_sandbox_unavailable",
            Error::SandboxFailed { .. } => "sandbox_failed",
            Error::Io { .. } => "io",
        }
    }

    /// One representative value per variant; keeps the schema's error enum exhaustive.
    pub fn examples() -> Vec<Error> {
        let rows = vec![
            Error::Usage("missing --".into()),
            Error::ConfigInvalid {
                path: CONFIG_FILE.into(),
                detail: "unknown key `x`".into(),
            },
            Error::HookInputInvalid("not JSON".into()),
            Error::NotARepository { dir: "/tmp".into() },
            Error::NoWorkspace {
                root: "/tmp/p".into(),
            },
            Error::NoPolicy {
                path: "~/.chrysopoet/workspaces/w/poet-sandbox/policy.toml".into(),
            },
            Error::PoetSandboxUnavailable("not on the PATH".into()),
            Error::SandboxFailed {
                code: Some("runner_refused".into()),
                detail: "the runner refused".into(),
            },
            Error::Io {
                path: "/x".into(),
                detail: "denied".into(),
            },
        ];
        for row in &rows {
            match row {
                Error::Usage(_)
                | Error::ConfigInvalid { .. }
                | Error::HookInputInvalid(_)
                | Error::NotARepository { .. }
                | Error::NoWorkspace { .. }
                | Error::NoPolicy { .. }
                | Error::PoetSandboxUnavailable(_)
                | Error::SandboxFailed { .. }
                | Error::Io { .. } => {}
            }
        }
        rows
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Usage(m) => write!(f, "{m}"),
            Error::ConfigInvalid { path, detail } => write!(f, "{path}: {detail}"),
            Error::HookInputInvalid(d) => write!(f, "the hook's input is not valid: {d}"),
            Error::NotARepository { dir } => write!(f, "{dir} is not in a git repository"),
            Error::NoWorkspace { root } => write!(f, "{root} is not in a workspace"),
            Error::NoPolicy { path } => {
                write!(f, "the workspace has no poet-sandbox policy at {path}")
            }
            Error::PoetSandboxUnavailable(d) => write!(f, "poet-sandbox cannot be started: {d}"),
            Error::SandboxFailed {
                code: Some(c),
                detail,
            } => write!(f, "the sandbox failed ({c}): {detail}"),
            Error::SandboxFailed { code: None, detail } => {
                write!(f, "the sandbox failed: {detail}")
            }
            Error::Io { path, detail } => write!(f, "{path}: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

/// The owner's hook configuration (`.poet-sandbox/hook.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    kinds: Vec<Vec<String>>,
    excludes: Vec<Vec<String>>,
    /// When `true`, only repositories whose workspace already has a policy file are claimed.
    /// When `false` (default), uninitialized Git repositories are claimed in offline zero-config
    /// mode.
    pub require_policy: bool,
}

impl Config {
    /// Parses a hook TOML config file.
    ///
    /// Accepted keys:
    /// - `commands`: list of non-empty command prefix strings (or `"*"` to claim all commands)
    /// - `exclude`: optional list of command prefixes never claimed
    /// - `require_policy`: optional boolean (default `false`)
    pub fn parse(path: &str, text: &str) -> Result<Config, Error> {
        let invalid = |detail: String| Error::ConfigInvalid {
            path: path.to_string(),
            detail,
        };
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| invalid(e.message().to_string()))?;
        let mut kinds = Vec::new();
        let mut excludes = Vec::new();
        let mut require_policy = false;
        for (key, value) in &table {
            match key.as_str() {
                "commands" => {
                    kinds = parse_command_list(value, "commands", &invalid)?;
                }
                "exclude" => {
                    excludes = parse_command_list(value, "exclude", &invalid)?;
                }
                "require_policy" => {
                    require_policy = value
                        .as_bool()
                        .ok_or_else(|| invalid("`require_policy` must be a boolean".into()))?;
                }
                other => {
                    return Err(invalid(format!(
                        "unknown key `{other}`; accepted keys are `commands`, `exclude` and `require_policy`"
                    )));
                }
            }
        }
        Ok(Config {
            kinds,
            excludes,
            require_policy,
        })
    }

    /// Whether `commands` includes the `"*"` wildcard.
    pub fn matches_any(&self) -> bool {
        self.kinds.iter().any(|k| k.len() == 1 && k[0] == "*")
    }

    /// Longest configured command kind matching `words`.
    pub fn kind_of(&self, words: &[&str]) -> Option<String> {
        longest_prefix(&self.kinds, words)
    }

    /// Longest configured exclude prefix matching `words`.
    pub fn excluded_of(&self, words: &[&str]) -> Option<String> {
        longest_prefix(&self.excludes, words)
    }
}

fn parse_command_list(
    value: &toml::Value,
    key: &str,
    invalid: &impl Fn(String) -> Error,
) -> Result<Vec<Vec<String>>, Error> {
    let list = value
        .as_array()
        .ok_or_else(|| invalid(format!("`{key}` is not a list of strings")))?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let text = item
            .as_str()
            .ok_or_else(|| invalid(format!("`{key}` is not a list of strings")))?;
        let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return Err(invalid(format!("an entry of `{key}` is empty")));
        }
        out.push(words);
    }
    Ok(out)
}

fn longest_prefix(prefixes: &[Vec<String>], words: &[&str]) -> Option<String> {
    let first_base = words.first().map(|w| w.rsplit('/').next().unwrap_or(w));
    prefixes
        .iter()
        .filter(|kind| {
            if kind.len() == 1 && kind[0] == "*" {
                return false;
            }
            if kind.len() > words.len() {
                return false;
            }
            kind.iter().enumerate().all(|(idx, k)| {
                if idx == 0 {
                    words[0] == k || first_base == Some(k.as_str())
                } else {
                    words[idx] == k
                }
            })
        })
        .max_by_key(|kind| kind.len())
        .map(|kind| kind.join(" "))
}

/// Wire format of a `PreToolUse` hook payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HookProtocol {
    /// Snake-case `tool_name`/`tool_input` input with `hookSpecificOutput.updatedInput` output.
    #[default]
    Standard,
    /// CamelCase `toolCall`/`args.CommandLine` input with `decision`/`overwrite` output.
    CamelCase,
}

/// A shell tool call as delivered to a `PreToolUse` hook on stdin.
#[derive(Debug, Clone, PartialEq)]
pub struct HookCall {
    /// Working directory of the command.
    pub cwd: PathBuf,
    /// Command line string.
    pub command: String,
    /// Full `tool_input` object preserved when rewriting `command` in [`HookProtocol::Standard`].
    pub tool_input: Map<String, Value>,
    /// Wire protocol detected from the incoming hook payload.
    pub protocol: HookProtocol,
}

/// Parses a `PreToolUse` hook JSON payload (either `tool_name`/`tool_input` or camelCase
/// `toolCall`/`args.CommandLine`). Returns `Ok(None)` for non-shell tools or daemon calls.
pub fn parse_hook_input(text: &str) -> Result<Option<HookCall>, Error> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| Error::HookInputInvalid(e.to_string()))?;
    let object = value
        .as_object()
        .ok_or_else(|| Error::HookInputInvalid("not a JSON object".into()))?;
    if let Some(tool_call_value) = object.get("toolCall") {
        let tool_call = tool_call_value
            .as_object()
            .ok_or_else(|| Error::HookInputInvalid("toolCall is not an object".into()))?;
        if tool_call.get("name").and_then(Value::as_str) != Some("run_command") {
            return Ok(None);
        }
        let args = match tool_call.get("args") {
            Some(Value::Object(map)) => map,
            _ => {
                return Err(Error::HookInputInvalid(
                    "toolCall.args is not an object".into(),
                ))
            }
        };
        if args.get("IsDaemon").and_then(Value::as_bool) == Some(true) {
            return Ok(None);
        }
        let command = match args.get("CommandLine") {
            Some(Value::String(c)) => c.clone(),
            _ => {
                return Err(Error::HookInputInvalid(
                    "toolCall.args.CommandLine is not a string".into(),
                ))
            }
        };
        let cwd = match object.get("cwd") {
            Some(Value::String(c)) if Path::new(c).is_absolute() => PathBuf::from(c),
            _ => {
                return Err(Error::HookInputInvalid(
                    "cwd is not an absolute path".into(),
                ))
            }
        };
        return Ok(Some(HookCall {
            cwd,
            command,
            tool_input: Map::new(),
            protocol: HookProtocol::CamelCase,
        }));
    }
    if object.get("tool_name").and_then(Value::as_str) != Some("Bash") {
        return Ok(None);
    }
    let tool_input = match object.get("tool_input") {
        Some(Value::Object(map)) => map.clone(),
        _ => {
            return Err(Error::HookInputInvalid(
                "tool_input is not an object".into(),
            ))
        }
    };
    let command = match tool_input.get("command") {
        Some(Value::String(c)) => c.clone(),
        _ => {
            return Err(Error::HookInputInvalid(
                "tool_input.command is not a string".into(),
            ))
        }
    };
    let cwd = match object.get("cwd") {
        Some(Value::String(c)) if Path::new(c).is_absolute() => PathBuf::from(c),
        _ => {
            return Err(Error::HookInputInvalid(
                "cwd is not an absolute path".into(),
            ))
        }
    };
    Ok(Some(HookCall {
        cwd,
        command,
        tool_input,
        protocol: HookProtocol::Standard,
    }))
}

/// Reason a command is left to the host (or the `--then` hook).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// The command line is empty or comments only.
    Empty,
    /// The command line has unclosed quotes or malformed shell syntax.
    InvalidShell,
    /// One of the command segments matches `exclude`.
    Excluded,
    /// No segment matched `commands`, or a non-neutral segment was not in `commands`.
    NotNamed,
    /// The working directory (or an explicit target path) is not inside a Git repository.
    NotInRepository,
    /// Command segments target paths in more than one distinct Git repository.
    MultipleRepositories,
    /// `require_policy = true` and the repository has no workspace policy.
    NoPolicy,
    /// `poet-sandbox` is unavailable.
    SandboxUnavailable,
}

/// Outcome of hook classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Route the command (simple or compound) into poet-sandbox's VM sandbox.
    Claim {
        /// The matched command kind (or `"*"` for wildcard configs).
        kind: String,
        /// The enclosing Git repository root.
        root: PathBuf,
    },
    /// Leave the command to the host or `--then` hook.
    Pass(Pass),
}

/// Policy state reported by `poet-sandbox policy path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyState {
    /// A policy file exists at this path.
    Present(PathBuf),
    /// The workspace exists, with no policy file yet.
    Absent(PathBuf),
    /// The directory is not yet registered in a workspace.
    NoWorkspace,
}

/// Output stream of a guest command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// How the guest command terminated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// Normal exit code.
    Code(i32),
    /// Terminated by a signal.
    Signal(i32),
    /// Timed out or interrupted.
    TimedOut,
    /// Could not be started in the guest.
    NotStarted(String),
}

impl Exit {
    /// POSIX shell exit code corresponding to this termination.
    pub fn code(&self) -> i32 {
        match self {
            Exit::Code(c) => *c,
            Exit::Signal(s) => 128 + s,
            Exit::TimedOut => EXIT_TIMED_OUT,
            Exit::NotStarted(_) => EXIT_NOT_STARTED,
        }
    }
}

/// Counts of added, changed and deleted paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// Added paths.
    pub added: u64,
    /// Changed paths.
    pub changed: u64,
    /// Deleted paths.
    pub deleted: u64,
}

impl Counts {
    /// Sum of added, changed and deleted counts.
    pub fn total(&self) -> u64 {
        self.added + self.changed + self.deleted
    }
}

/// Domain event streamed from a `poet-sandbox vm session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Chunk of command output.
    Output(Stream, String),
    /// Command exit.
    Exited(Exit),
    /// Session finished with receipt and changeset.
    Finished(Finished),
}

/// Final summary of a kept sandbox session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Kept copy ID.
    pub kept: Option<String>,
    /// Reviewable changeset counts.
    pub changes: Counts,
    /// File and symlink paths to keep in the git patch.
    pub paths: BTreeSet<String>,
    /// Gitignored changes excluded from review.
    pub ignored: Counts,
    /// Suggested policy hosts line when outbound hosts were refused.
    pub policy_line: Option<String>,
    /// Signed receipt JSON document.
    pub receipt: String,
}

/// Request to run a single command inside a kept `poet-sandbox vm session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    /// Enclosing Git repository root.
    pub root: PathBuf,
    /// Explicit workspace policy file, or `None` for zero-config auto-detected offline mode.
    pub policy: Option<PathBuf>,
    /// Whether to silently initialize the workspace when absent (`--init`).
    pub init: bool,
    /// Additional allowed outbound hosts (`--allow-host`).
    pub allow_hosts: Vec<String>,
    /// Additional host directories scanned for toolchain manifests in zero-config mode
    /// (`--detect-dir`).
    pub detect_dirs: Vec<PathBuf>,
    /// Toolchains ensured in zero-config mode when no manifest declares them (`--toolchain`).
    pub toolchains: Vec<String>,
    /// Command argv passed to the guest (`["sh", "-c", ...]`).
    pub argv: Vec<String>,
    /// Guest working directory, or `None` for `/work`.
    pub dir: Option<String>,
    /// Read-only seeds mounted into `/work/<path>`.
    pub seeds: Vec<SeedMount>,
}

/// One read-only seed mounted into a sandbox session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedMount {
    /// Relative path under `/work`.
    pub path: String,
    /// Seed image SHA-256 digest.
    pub digest: String,
}

/// Metadata for a stored seed in poet-sandbox's seed store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seed {
    /// Content digest (64 hex digits).
    pub digest: String,
    /// Label assigned when created.
    pub label: String,
}

/// Request to create a seed image from a kept session's copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedRequest {
    /// Repository root.
    pub root: PathBuf,
    /// Kept copy ID.
    pub kept: String,
    /// Relative path inside `/work`.
    pub path: String,
    /// Optional subpaths (`--only`) inside `path`.
    pub only: Vec<String>,
    /// Deterministic label for lookup and pruning.
    pub label: String,
}

/// How one language's build seed behaved during a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedStatus {
    /// Reused existing read-only seed(s) from an earlier fill.
    Used {
        /// Digests of mounted seeds.
        digests: Vec<String>,
    },
    /// Created new read-only seed(s) in a cold fill session and mounted them.
    Made {
        /// Digests of newly created seeds.
        digests: Vec<String>,
    },
    /// Fill failed (now or earlier for this lock key); command ran without this seed.
    FillFailed {
        /// Reason for the failure.
        reason: String,
    },
}

/// Per-language seed outcome recorded in [`RunReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedEntry {
    /// Language seeded (`rust`, `go`, `node`, `python`).
    pub language: seed::Language,
    /// What happened for this language.
    pub status: SeedStatus,
}

/// System boundary port implemented by [`host::System`] and fake hosts in tests.
pub trait Host {
    /// Enclosing Git repository root for `dir`.
    fn git_root(&self, dir: &Path) -> Option<PathBuf>;
    /// Canonicalizes `dir` if it exists as a directory on the host.
    fn canonical_dir(&self, dir: &Path) -> Option<PathBuf> {
        let _ = dir;
        None
    }
    /// Workspace policy state for `root`.
    fn policy(&self, root: &Path) -> Result<PolicyState, Error>;
    /// Runs one kept VM session, streaming events to `event`.
    fn session(
        &self,
        request: &SessionRequest,
        event: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), Error>;
    /// Extracts a filtered git patch of `paths` from `kept` to `out`, returning any missing paths.
    fn patch(
        &self,
        kept: &str,
        out: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Error>;
    /// Deletes a kept copy.
    fn delete_kept(&self, kept: &str) -> Result<(), Error>;
    /// Pipes `output` through `condenser` when available.
    fn condense(&self, command: &str, output: &str, full: &Path) -> Option<String>;
    /// Writes bytes to `path`, creating parent directories.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), Error>;
    /// Reads `path`, returning `Ok(None)` if not found.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, Error>;
    /// Lists tracked and unignored files of `root` relative to `root`.
    fn repository_files(&self, root: &Path) -> Result<Vec<String>, Error>;
    /// Lists stored seeds for `root`'s workspace.
    fn seeds(&self, root: &Path) -> Result<Vec<Seed>, Error>;
    /// Creates a new seed image from a kept copy.
    fn make_seed(&self, request: &SeedRequest) -> Result<Seed, Error>;
    /// Deletes an obsolete seed by digest.
    fn delete_seed(&self, root: &Path, digest: &str) -> Result<(), Error>;
}

/// Unwraps any leading `cd <dir> && <rest>` segments whose target directory exists on the host,
/// returning the resolved host directory and remaining command script.
///
/// This ensures commands like `cd /abs/path/to/nested-repo && cargo test` or
/// `cd repos/sub && cargo test` resolve against the target repository's Git root, toolchain
/// auto-detection, build seeds, and guest `/work` mount instead of failing inside the VM with
/// a host path or a parent repo that lacks the target toolchain.
pub fn resolve_leading_cd(host: &dyn Host, dir: &Path, command: &str) -> (PathBuf, String) {
    let mut current_dir = dir.to_path_buf();
    let mut current_cmd = command.to_string();
    while let Some((target, rest)) = shell::strip_leading_cd(&current_cmd) {
        let candidate = if Path::new(&target).is_absolute() {
            PathBuf::from(&target)
        } else {
            current_dir.join(&target)
        };
        let Some(resolved) = host.canonical_dir(&candidate) else {
            break;
        };
        current_dir = resolved;
        current_cmd = rest;
    }
    (current_dir, current_cmd)
}

/// Result of resolving a command's leading `cd` and explicit project/manifest path flags
/// (`cargo --manifest-path`, `go -C`, `npm`/`pnpm --prefix`/`-C`/`--dir`, `yarn --cwd`,
/// `uv --project`/`--directory`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolution {
    /// Resolved to at most one repository root.
    Single {
        /// Effective host working directory inside `root` (or `dir` when outside any repository).
        dir: PathBuf,
        /// Enclosing Git repository root, if `dir` is inside a repository.
        root: Option<PathBuf>,
        /// Subdirectories inside `root` (from explicit `--manifest-path`/`-C`/`--prefix`/etc.
        /// flags or a subdirectory `cwd`) scanned before `root` for toolchain auto-detection.
        detect_dirs: Vec<PathBuf>,
        /// Command string ready for guest execution, with resolved nested or absolute host target
        /// paths rewritten to `/work/...`.
        guest_command: String,
    },
    /// An explicit target path points outside any Git repository (or to a missing absolute host
    /// path).
    OutsideRepository,
    /// Command segments target paths in more than one distinct Git repository.
    MultipleRepositories,
}

/// Resolves leading `cd <dir> &&` prefixes and explicit project/manifest path flags
/// (`--manifest-path`, `-C`, `--prefix`, `--cwd`, `--project`) to the target Git repository root
/// and guest-relative `/work/...` paths.
pub fn resolve_command_target(host: &dyn Host, dir: &Path, command: &str) -> TargetResolution {
    let (cd_dir, cd_cmd) = resolve_leading_cd(host, dir, command);
    let segments = match shell::extract_target_paths(&cd_cmd) {
        Ok(segs) => segs,
        Err(_) => {
            let root = host.git_root(&cd_dir);
            let detect_dirs = subdir_detect_dirs(root.as_deref(), &cd_dir);
            return TargetResolution::Single {
                root,
                dir: cd_dir,
                detect_dirs,
                guest_command: cd_cmd,
            };
        }
    };

    if segments.iter().all(|s| s.targets.is_empty()) {
        let root = host.git_root(&cd_dir);
        let detect_dirs = subdir_detect_dirs(root.as_deref(), &cd_dir);
        return TargetResolution::Single {
            root,
            dir: cd_dir,
            detect_dirs,
            guest_command: cd_cmd,
        };
    }

    let mut roots: BTreeSet<PathBuf> = BTreeSet::new();
    let mut resolved_args: Vec<(shell::TargetPathArg, PathBuf, Option<std::ffi::OsString>)> =
        Vec::new();
    let mut has_implicit_segment = false;

    for seg in &segments {
        if seg.targets.is_empty() {
            if let Some(prog) = seg.program.as_deref() {
                if !shell::is_neutral_helper(prog) {
                    has_implicit_segment = true;
                }
            }
            continue;
        }
        for arg in &seg.targets {
            if arg.value == "/work" || arg.value.starts_with("/work/") {
                continue;
            }
            let raw = Path::new(&arg.value);
            let candidate = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                cd_dir.join(raw)
            };
            let (dir_candidate, file_name) = match arg.kind {
                shell::TargetPathKind::ManifestFile => {
                    let Some(name) = candidate.file_name() else {
                        continue;
                    };
                    let parent = candidate
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or(cd_dir.as_path());
                    (parent.to_path_buf(), Some(name.to_os_string()))
                }
                shell::TargetPathKind::Directory => (candidate, None),
            };
            let Some(canon_dir) = host.canonical_dir(&dir_candidate) else {
                if raw.is_absolute() {
                    return TargetResolution::OutsideRepository;
                }
                continue;
            };
            let Some(target_root) = host.git_root(&canon_dir) else {
                return TargetResolution::OutsideRepository;
            };
            roots.insert(target_root);
            resolved_args.push((arg.clone(), canon_dir, file_name));
        }
    }

    if resolved_args.is_empty() {
        let root = host.git_root(&cd_dir);
        let detect_dirs = subdir_detect_dirs(root.as_deref(), &cd_dir);
        return TargetResolution::Single {
            root,
            dir: cd_dir,
            detect_dirs,
            guest_command: cd_cmd,
        };
    }

    let cd_root = host.git_root(&cd_dir);
    if has_implicit_segment {
        match &cd_root {
            Some(r) => {
                roots.insert(r.clone());
            }
            None => return TargetResolution::OutsideRepository,
        }
    }

    if roots.len() > 1 {
        return TargetResolution::MultipleRepositories;
    }

    let target_root = roots.into_iter().next().expect("roots has one entry");
    let switched_root = cd_root.as_ref() != Some(&target_root);
    let new_dir = if switched_root {
        target_root.clone()
    } else {
        cd_dir
    };

    let mut detect_dirs = Vec::new();
    let mut replacements = Vec::new();
    for (arg, canon_dir, file_name) in resolved_args {
        if canon_dir != target_root && !detect_dirs.contains(&canon_dir) {
            detect_dirs.push(canon_dir.clone());
        }
        if switched_root || Path::new(&arg.value).is_absolute() {
            let guest_parent = guest_dir(&target_root, &canon_dir)
                .ok()
                .flatten()
                .unwrap_or_else(|| "/work".to_string());
            let guest_path = match file_name {
                Some(name) => format!("{guest_parent}/{}", name.to_string_lossy()),
                None => guest_parent,
            };
            replacements.push((
                arg.start,
                arg.end,
                format!("{}{}", arg.prefix, shell::quote_if_needed(&guest_path)),
            ));
        }
    }
    if new_dir != target_root && !detect_dirs.contains(&new_dir) {
        detect_dirs.push(new_dir.clone());
    }

    TargetResolution::Single {
        dir: new_dir,
        root: Some(target_root),
        detect_dirs,
        guest_command: shell::rewrite_spans(&cd_cmd, &replacements),
    }
}

fn subdir_detect_dirs(root: Option<&Path>, dir: &Path) -> Vec<PathBuf> {
    match root {
        Some(r) if dir != r => vec![dir.to_path_buf()],
        _ => Vec::new(),
    }
}

/// Decides whether a `PreToolUse` Bash command (simple or compound) is claimed for poet-sandbox.
pub fn decide(config: &Config, call: &HookCall, host: &dyn Host) -> Verdict {
    let (_effective_cwd, effective_cmd) = resolve_leading_cd(host, &call.cwd, &call.command);
    let segments = match shell::parse_segments(&effective_cmd) {
        Ok(segs) => segs,
        Err(shell::ShellError::Empty) => return Verdict::Pass(Pass::Empty),
        Err(shell::ShellError::UnclosedQuote) => return Verdict::Pass(Pass::InvalidShell),
    };

    let mut matched_kind: Option<String> = None;
    let any = config.matches_any();
    for segment in &segments {
        let words = segment.effective_words();
        if words.is_empty() {
            continue;
        }
        if config.excluded_of(&words).is_some() {
            return Verdict::Pass(Pass::Excluded);
        }
        if let Some(kind) = config.kind_of(&words) {
            if matched_kind.is_none() {
                matched_kind = Some(kind);
            }
        } else if any {
            if matched_kind.is_none() {
                matched_kind = Some("*".into());
            }
        } else if !shell::is_neutral_helper(words[0]) {
            return Verdict::Pass(Pass::NotNamed);
        }
    }

    let Some(kind) = matched_kind else {
        return Verdict::Pass(Pass::NotNamed);
    };
    let root = match resolve_command_target(host, &call.cwd, &call.command) {
        TargetResolution::Single {
            root: Some(root), ..
        } => root,
        TargetResolution::Single { root: None, .. } | TargetResolution::OutsideRepository => {
            return Verdict::Pass(Pass::NotInRepository);
        }
        TargetResolution::MultipleRepositories => {
            return Verdict::Pass(Pass::MultipleRepositories);
        }
    };
    match host.policy(&root) {
        Ok(PolicyState::Present(_)) => Verdict::Claim { kind, root },
        Ok(PolicyState::Absent(_) | PolicyState::NoWorkspace) if !config.require_policy => {
            Verdict::Claim { kind, root }
        }
        Ok(_) => Verdict::Pass(Pass::NoPolicy),
        Err(_) => Verdict::Pass(Pass::SandboxUnavailable),
    }
}

/// Builds the `PreToolUse` JSON rewrite answer sending a claimed command to `poet-sandbox-hook run`.
pub fn hook_answer(call: &HookCall, exe: &Path, kind: &str) -> Value {
    let command = format!(
        "{} run --dir {} -- {}",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(&call.cwd.to_string_lossy()),
        shell_quote(&call.command)
    );
    let reason = format!(
        "`{kind}` runs in poet-sandbox's VM sandbox; its writes come back as a reviewable patch"
    );
    match call.protocol {
        HookProtocol::Standard => {
            let mut input = call.tool_input.clone();
            input.insert("command".into(), Value::String(command));
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow",
                    "permissionDecisionReason": reason,
                    "updatedInput": Value::Object(input),
                }
            })
        }
        HookProtocol::CamelCase => json!({
            "decision": "allow",
            "reason": reason,
            "overwrite": {
                "CommandLine": command,
            }
        }),
    }
}

/// Maps host directory `dir` inside `root` to its guest `/work/...` path (`None` for `/work`).
pub fn guest_dir(root: &Path, dir: &Path) -> Result<Option<String>, Error> {
    let rel = dir.strip_prefix(root).map_err(|_| Error::NotARepository {
        dir: dir.display().to_string(),
    })?;
    let mut out = String::from("/work");
    for part in rel.components() {
        match part {
            Component::Normal(name) => {
                out.push('/');
                out.push_str(&name.to_string_lossy());
            }
            Component::CurDir => {}
            _ => {
                return Err(Error::Usage(format!(
                    "{} is not a plain folder of the repository",
                    dir.display()
                )));
            }
        }
    }
    Ok((out != "/work").then_some(out))
}

/// Request to execute a shell command inside poet-sandbox's VM sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Working directory inside a Git repository.
    pub dir: PathBuf,
    /// Shell command line (simple or compound) run via `sh -c`.
    pub command: String,
    /// Directory storing patches, receipts and seed failure marks.
    pub data_dir: PathBuf,
    /// Whether to condense command output via `condenser` when available.
    pub condense: bool,
    /// Whether to prepare and mount automatic multi-language read-only build seeds.
    pub use_seeds: bool,
    /// Additional outbound hosts allowed for this run.
    pub allow_hosts: Vec<String>,
    /// Allow zero-config offline execution when the repository has no workspace or policy yet.
    pub zero_config: bool,
}

/// Structured result of a sandboxed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// How the guest command ended.
    pub exit: Exit,
    /// Path to the filtered git patch when reviewable file changes occurred.
    pub patch: Option<PathBuf>,
    /// Path to the signed receipt JSON.
    pub receipt: PathBuf,
    /// Reviewable change counts.
    pub changes: Counts,
    /// Gitignored change counts left out of the patch.
    pub ignored: Counts,
    /// Suggested policy hosts line when hosts were refused.
    pub policy_line: Option<String>,
    /// Condensed output when `condense` was enabled.
    pub condensed: Option<String>,
    /// Per-language read-only build seed outcomes for this run.
    pub seeds: Vec<SeedEntry>,
}

/// Runs a simple or compound shell command inside poet-sandbox's VM sandbox, automatically mounting
/// read-only build seeds for Rust, Go, Node and Python and returning reviewable writes as a patch.
pub fn run(
    host: &dyn Host,
    request: &RunRequest,
    output: &mut dyn FnMut(Stream, &str),
) -> Result<RunReport, Error> {
    let (effective_dir, effective_command, root, detect_dirs) =
        match resolve_command_target(host, &request.dir, &request.command) {
            TargetResolution::Single {
                dir,
                root: Some(root),
                detect_dirs,
                guest_command,
            } => (dir, guest_command, root, detect_dirs),
            TargetResolution::Single {
                dir, root: None, ..
            } => {
                return Err(Error::NotARepository {
                    dir: dir.display().to_string(),
                });
            }
            TargetResolution::OutsideRepository | TargetResolution::MultipleRepositories => {
                let (dir, cmd) = resolve_leading_cd(host, &request.dir, &request.command);
                let root = host.git_root(&dir).ok_or_else(|| Error::NotARepository {
                    dir: dir.display().to_string(),
                })?;
                let detect_dirs = subdir_detect_dirs(Some(&root), &dir);
                (dir, cmd, root, detect_dirs)
            }
        };
    let policy = match host.policy(&root)? {
        PolicyState::Present(p) => Some(p),
        PolicyState::Absent(p) => {
            if request.zero_config {
                None
            } else {
                return Err(Error::NoPolicy {
                    path: p.display().to_string(),
                });
            }
        }
        PolicyState::NoWorkspace => {
            if request.zero_config {
                None
            } else {
                return Err(Error::NoWorkspace {
                    root: root.display().to_string(),
                });
            }
        }
    };
    let dir = guest_dir(&root, &effective_dir)?;
    let toolchains: Vec<String> = seed::languages_for_command(&effective_command)
        .into_iter()
        .map(|lang| lang.name().to_string())
        .collect();
    let prepared_seeds = if request.use_seeds {
        prepare_seeds(
            host,
            &root,
            policy.as_deref(),
            &detect_dirs,
            request,
            &effective_command,
            output,
        )?
    } else {
        PreparedSeeds::default()
    };
    let guest_script = seed::wrap_command_with_prelude(
        &effective_command,
        &prepared_seeds.env_defaults,
        &prepared_seeds.prepend_paths,
        &prepared_seeds.preludes,
    );
    let session = SessionRequest {
        root: root.clone(),
        policy,
        init: request.zero_config,
        allow_hosts: request.allow_hosts.clone(),
        detect_dirs,
        toolchains,
        argv: vec!["sh".into(), "-c".into(), guest_script],
        dir,
        seeds: prepared_seeds.mounts,
    };
    let mut gathered = String::new();
    let mut exit = None;
    let mut finished = None;
    host.session(&session, &mut |event| match event {
        SessionEvent::Output(stream, text) if request.condense => {
            let _ = stream;
            gathered.push_str(&text);
        }
        SessionEvent::Output(stream, text) => output(stream, &text),
        SessionEvent::Exited(e) => exit = Some(e),
        SessionEvent::Finished(f) => finished = Some(f),
    })?;
    let finished = finished.ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session ended without its finished event".into(),
    })?;
    let exit = exit.ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session ended without the command's exit".into(),
    })?;
    let kept_id = finished.kept.clone().ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session kept no copy".into(),
    })?;
    let run_dir = request.data_dir.join("runs").join(&kept_id);
    let receipt = run_dir.join("receipt.json");
    host.write(&receipt, finished.receipt.as_bytes())?;
    let condensed = if request.condense {
        let full = run_dir.join("output.txt");
        host.write(&full, gathered.as_bytes())?;
        Some(
            host.condense(&effective_command, &gathered, &full)
                .unwrap_or(gathered),
        )
    } else {
        None
    };
    let patch = if finished.paths.is_empty() {
        None
    } else {
        let patch = run_dir.join("changes.patch");
        let missing = host.patch(&kept_id, &patch, &finished.paths)?;
        if !missing.is_empty() {
            return Err(Error::SandboxFailed {
                code: None,
                detail: format!(
                    "the patch of kept copy {kept_id} has no change for {}; the copy is kept",
                    missing.into_iter().collect::<Vec<_>>().join(", ")
                ),
            });
        }
        Some(patch)
    };
    host.delete_kept(&kept_id)?;
    Ok(RunReport {
        exit,
        patch,
        receipt,
        changes: finished.changes,
        ignored: finished.ignored,
        policy_line: finished.policy_line,
        condensed,
        seeds: prepared_seeds.entries,
    })
}

#[derive(Default)]
struct PreparedSeeds {
    mounts: Vec<SeedMount>,
    env_defaults: Vec<(String, String)>,
    prepend_paths: Vec<String>,
    preludes: Vec<String>,
    entries: Vec<SeedEntry>,
}

/// Finds or creates read-only build seeds for every seedable language invoked by `command`.
fn prepare_seeds(
    host: &dyn Host,
    root: &Path,
    policy: Option<&Path>,
    detect_dirs: &[PathBuf],
    request: &RunRequest,
    command: &str,
    output: &mut dyn FnMut(Stream, &str),
) -> Result<PreparedSeeds, Error> {
    let languages = seed::languages_for_command(command);
    if languages.is_empty() {
        return Ok(PreparedSeeds::default());
    }
    let repo_files = host.repository_files(root)?;
    let policy_bytes = match policy {
        Some(p) => host.read(p)?,
        None => None,
    };
    let policy_lock = match policy {
        Some(p) => host.read(&p.with_file_name("policy.lock"))?,
        None => None,
    };
    let mut existing_seeds = host.seeds(root)?;
    let mut prepared = PreparedSeeds::default();
    if languages.contains(&seed::Language::Rust) {
        prepared.preludes.push(seed::RUST_JOBS_GUARD.to_string());
    }

    for language in languages {
        let Some(plan) =
            seed::plan_for_language(language, root, &repo_files, policy_lock.as_deref(), |p| {
                host.read(p)
            })?
        else {
            continue;
        };

        // Check whether every planned artifact already exists in the seed store.
        let mut matched_mounts = Vec::with_capacity(plan.artifacts.len());
        let mut matched_digests = Vec::with_capacity(plan.artifacts.len());
        for artifact in &plan.artifacts {
            if let Some(found) = existing_seeds
                .iter()
                .rev()
                .find(|s| s.label == artifact.label)
            {
                matched_mounts.push(SeedMount {
                    path: artifact.path.clone(),
                    digest: found.digest.clone(),
                });
                matched_digests.push(found.digest.clone());
            }
        }
        if matched_mounts.len() == plan.artifacts.len() {
            prepared.mounts.extend(matched_mounts);
            prepared.env_defaults.extend(plan.env_defaults);
            prepared.prepend_paths.extend(plan.prepend_paths);
            prepared.entries.push(SeedEntry {
                language,
                status: SeedStatus::Used {
                    digests: matched_digests,
                },
            });
            continue;
        }

        // Skip filling if an earlier fill for this exact key + policy state already failed.
        let mark_stem =
            seed::failure_mark_key(&plan, policy_bytes.as_deref(), &request.allow_hosts);
        let mark = request
            .data_dir
            .join("seeds")
            .join(format!("{mark_stem}.failed"));
        if host.read(&mark)?.is_some() {
            prepared.entries.push(SeedEntry {
                language,
                status: SeedStatus::FillFailed {
                    reason: format!(
                        "an earlier {} seed fill with this key failed; {} says why, and deleting it tries again",
                        language.name(),
                        mark.display()
                    ),
                },
            });
            continue;
        }

        output(
            Stream::Stderr,
            &format!(
                "poet-sandbox-hook: preparing read-only {} build seed once for this run and later ones\n",
                language.name()
            ),
        );
        match fill_plan(host, root, policy, detect_dirs, request, &plan) {
            Ok(created) => {
                for artifact in &plan.artifacts {
                    for old in existing_seeds.iter().filter(|s| {
                        s.label.starts_with(&artifact.label_prefix) && s.label != artifact.label
                    }) {
                        let _ = host.delete_seed(root, &old.digest);
                    }
                }
                let mut digests = Vec::with_capacity(created.len());
                for (artifact, made) in plan.artifacts.iter().zip(created) {
                    prepared.mounts.push(SeedMount {
                        path: artifact.path.clone(),
                        digest: made.digest.clone(),
                    });
                    digests.push(made.digest.clone());
                    existing_seeds.push(made);
                }
                prepared.env_defaults.extend(plan.env_defaults);
                prepared.prepend_paths.extend(plan.prepend_paths);
                prepared.entries.push(SeedEntry {
                    language,
                    status: SeedStatus::Made { digests },
                });
            }
            Err(e) => {
                let transient_host_error = matches!(&e, Error::PoetSandboxUnavailable(_))
                    || matches!(
                        &e,
                        Error::SandboxFailed { code: Some(code), .. }
                            if code == "sandbox_unavailable"
                    );
                let reason = e.to_string();
                if !transient_host_error {
                    host.write(&mark, reason.as_bytes())?;
                }
                prepared.entries.push(SeedEntry {
                    language,
                    status: SeedStatus::FillFailed { reason },
                });
            }
        }
    }

    Ok(prepared)
}

fn fill_plan(
    host: &dyn Host,
    root: &Path,
    policy: Option<&Path>,
    detect_dirs: &[PathBuf],
    request: &RunRequest,
    plan: &seed::SeedPlan,
) -> Result<Vec<Seed>, Error> {
    let mut allow_hosts = request.allow_hosts.clone();
    if policy.is_none() {
        for host in &plan.fill_hosts {
            if !allow_hosts.iter().any(|h| h == host) {
                allow_hosts.push(host.clone());
            }
        }
    }
    let session = SessionRequest {
        root: root.to_path_buf(),
        policy: policy.map(Path::to_path_buf),
        init: request.zero_config,
        allow_hosts,
        detect_dirs: detect_dirs.to_vec(),
        toolchains: vec![plan.language.name().to_string()],
        argv: vec!["sh".into(), "-c".into(), plan.fill_script.clone()],
        dir: None,
        seeds: Vec::new(),
    };
    let mut gathered = String::new();
    let mut exit = None;
    let mut finished = None;
    host.session(&session, &mut |event| match event {
        SessionEvent::Output(_, text) => gathered.push_str(&text),
        SessionEvent::Exited(e) => exit = Some(e),
        SessionEvent::Finished(f) => finished = Some(f),
    })?;
    let kept = finished
        .as_ref()
        .and_then(|f| f.kept.clone())
        .ok_or_else(|| Error::SandboxFailed {
            code: None,
            detail: "the fill session kept no copy".into(),
        })?;
    let run_dir = request.data_dir.join("runs").join(&kept);
    let full = run_dir.join("output.txt");
    let policy_line = finished.as_ref().and_then(|f| f.policy_line.clone());
    let made = host
        .write(
            &run_dir.join("receipt.json"),
            finished.map(|f| f.receipt).unwrap_or_default().as_bytes(),
        )
        .and_then(|()| host.write(&full, gathered.as_bytes()))
        .and_then(|()| match exit {
            Some(Exit::Code(0)) => {
                let mut created = Vec::with_capacity(plan.artifacts.len());
                for artifact in &plan.artifacts {
                    created.push(host.make_seed(&SeedRequest {
                        root: root.to_path_buf(),
                        kept: kept.clone(),
                        path: artifact.path.clone(),
                        only: artifact.only.clone(),
                        label: artifact.label.clone(),
                    })?);
                }
                Ok(created)
            }
            other => {
                let policy_hint = match policy_line {
                    Some(line) => format!(
                        "; the policy refused hosts, and would allow them with: {line}"
                    ),
                    None => String::new(),
                };
                let lock_hint = if plan.language == seed::Language::Rust
                    && gathered.contains("cannot update the lock file")
                {
                    "; Cargo.lock is out of sync with Cargo.toml (update Cargo.lock before seeding)"
                } else {
                    ""
                };
                Err(Error::SandboxFailed {
                    code: None,
                    detail: format!(
                        "the {} fill script ended with exit code {}{policy_hint}{lock_hint}; its output is in {}",
                        plan.language.name(),
                        other.map_or(EXIT_SANDBOX_FAILED, |e| e.code()),
                        full.display()
                    ),
                })
            }
        });
    let deleted = host.delete_kept(&kept);
    let made = made?;
    deleted?;
    Ok(made)
}

/// Copies from a git patch only the file sections belonging to `paths`, returning any paths that
/// had no section in the input patch.
pub fn filter_patch(
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    paths: &BTreeSet<String>,
) -> std::io::Result<BTreeSet<String>> {
    let mut missing = paths.clone();
    let mut keep = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Some(header) = line.strip_prefix(b"diff --git ") {
            keep = match diff_path(header) {
                Some(path) => missing.remove(&path) || paths.contains(&path),
                None => false,
            };
        }
        if keep {
            output.write_all(&line)?;
        }
    }
    Ok(missing)
}

fn diff_path(header: &[u8]) -> Option<String> {
    let header = header.strip_suffix(b"\n").unwrap_or(header);
    let side = if header.first() == Some(&b'"') {
        unquote(&header[1..])?
    } else {
        let n = header.len().checked_sub(5)?;
        if n % 2 != 0 {
            return None;
        }
        let (a, b) = header.split_at(2 + n / 2);
        if b.strip_prefix(b" b/")? != &a[2..] {
            return None;
        }
        a.to_vec()
    };
    String::from_utf8(side.strip_prefix(b"a/")?.to_vec()).ok()
}

fn unquote(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut bytes = text.iter().copied();
    while let Some(b) = bytes.next() {
        match b {
            b'"' => return Some(out),
            b'\\' => {
                let e = bytes.next()?;
                out.push(match e {
                    b'a' => 7,
                    b'b' => 8,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 11,
                    b'f' => 12,
                    b'r' => b'\r',
                    b'0'..=b'7' => {
                        let (d2, d3) = (bytes.next()?, bytes.next()?);
                        let digit = |d: u8| (b'0'..=b'7').contains(&d).then(|| u32::from(d - b'0'));
                        u8::try_from(digit(e)? * 64 + digit(d2)? * 8 + digit(d3)?).ok()?
                    }
                    other => other,
                });
            }
            other => out.push(other),
        }
    }
    None
}

/// Serializes [`RunReport`] as the `--json` output of `poet-sandbox-hook run` and `poet-sandbox exec`.
pub fn report_json(report: &RunReport) -> Value {
    let counts = |c: &Counts| json!({"added": c.added, "changed": c.changed, "deleted": c.deleted});
    let exit = match &report.exit {
        Exit::Code(c) => json!({"code": c}),
        Exit::Signal(s) => json!({"signal": s}),
        Exit::TimedOut => json!({"timed_out": true}),
        Exit::NotStarted(r) => json!({"not_started": r}),
    };
    let seeds: Vec<Value> = report
        .seeds
        .iter()
        .map(|entry| match &entry.status {
            SeedStatus::Used { digests } => json!({
                "language": entry.language.name(),
                "status": "used",
                "digests": digests,
            }),
            SeedStatus::Made { digests } => json!({
                "language": entry.language.name(),
                "status": "made",
                "digests": digests,
            }),
            SeedStatus::FillFailed { reason } => json!({
                "language": entry.language.name(),
                "status": "fill_failed",
                "reason": reason,
            }),
        })
        .collect();
    json!({
        "exit": exit,
        "exit_code": report.exit.code(),
        "patch": report.patch.as_ref().map(|p| p.display().to_string()),
        "receipt": report.receipt.display().to_string(),
        "changes": counts(&report.changes),
        "ignored": counts(&report.ignored),
        "policy_line": report.policy_line,
        "seeds": seeds,
    })
}

/// Renders [`RunReport`] as a concise human/agent status line for stderr.
pub fn report_text(report: &RunReport) -> String {
    let c = &report.changes;
    let mut text = format!(
        "poet-sandbox-hook: exit code {} in poet-sandbox's VM sandbox; ",
        report.exit.code()
    );
    match &report.patch {
        Some(patch) => text.push_str(&format!(
            "{} changes (+{} ~{} -{}), not applied; review {}, then apply it with `git apply {}`",
            c.total(),
            c.added,
            c.changed,
            c.deleted,
            patch.display(),
            patch.display()
        )),
        None if c.total() > 0 => text.push_str(&format!(
            "{} changes to folders only, which a git patch does not carry",
            c.total()
        )),
        None => text.push_str("no changes"),
    }
    if report.ignored.total() > 0 {
        text.push_str(&format!(
            "; {} ignored files left out",
            report.ignored.total()
        ));
    }
    if let Some(line) = &report.policy_line {
        text.push_str(&format!(
            "; the policy refused hosts, and would allow them with: {line}"
        ));
    }
    for entry in &report.seeds {
        match &entry.status {
            SeedStatus::Used { digests } => text.push_str(&format!(
                "; {} seed reused ({})",
                entry.language.name(),
                digests.join(", ")
            )),
            SeedStatus::Made { digests } => text.push_str(&format!(
                "; {} seed created ({})",
                entry.language.name(),
                digests.join(", ")
            )),
            SeedStatus::FillFailed { reason } => text.push_str(&format!(
                "; {} seed fill failed (ran cold): {reason}",
                entry.language.name()
            )),
        }
    }
    text
}

/// JSON Schema of `poet-sandbox-hook`'s configuration, hook protocol, `run --json` output, `install --json`
/// output, MCP tools and every error code.
pub fn schema() -> Value {
    let counts = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["added", "changed", "deleted"],
        "properties": {
            "added": {"type": "integer", "minimum": 0},
            "changed": {"type": "integer", "minimum": 0},
            "deleted": {"type": "integer", "minimum": 0}
        }
    });
    let seed_entry = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["language", "status"],
        "properties": {
            "language": {"enum": ["rust", "go", "node", "python"]},
            "status": {"enum": ["used", "made", "fill_failed"]},
            "digests": {"type": "array", "items": {"type": "string"}},
            "reason": {"type": "string"}
        }
    });
    let codes: Vec<&str> = Error::examples().iter().map(Error::code).collect();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "input": {
            "config": {
                "description": "Hook configuration TOML (.poet-sandbox/hook.toml).",
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "commands": {
                        "description": "Command prefixes routed into poet-sandbox (or \"*\" for every Bash command).",
                        "type": "array",
                        "items": {"type": "string", "pattern": "\\S"}
                    },
                    "exclude": {
                        "description": "Command prefixes never routed into poet-sandbox.",
                        "type": "array",
                        "items": {"type": "string", "pattern": "\\S"}
                    },
                    "require_policy": {
                        "description": "When true, only workspaces with an existing policy file are claimed; when false (default), uninitialized Git repos run in offline zero-config mode.",
                        "type": "boolean"
                    }
                }
            },
            "hook": {
                "description": "PreToolUse hook JSON on stdin of `poet-sandbox-hook hook` (standard or camelCase protojson).",
                "oneOf": [
                    {
                        "type": "object",
                        "required": ["tool_name"],
                        "properties": {
                            "tool_name": {"type": "string"},
                            "cwd": {"type": "string"},
                            "tool_input": {"type": "object", "properties": {"command": {"type": "string"}}}
                        }
                    },
                    {
                        "type": "object",
                        "required": ["toolCall"],
                        "properties": {
                            "cwd": {"type": "string"},
                            "toolCall": {
                                "type": "object",
                                "required": ["name", "args"],
                                "properties": {
                                    "name": {"type": "string"},
                                    "args": {"type": "object", "properties": {"CommandLine": {"type": "string"}, "IsDaemon": {"type": "boolean"}}}
                                }
                            }
                        }
                    }
                ]
            }
        },
        "outputs": {
            "hook": {
                "description": "`poet-sandbox-hook hook` rewrite answer for a claimed command.",
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["hookSpecificOutput"],
                        "properties": {
                            "hookSpecificOutput": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": ["hookEventName", "permissionDecision", "permissionDecisionReason", "updatedInput"],
                                "properties": {
                                    "hookEventName": {"const": "PreToolUse"},
                                    "permissionDecision": {"const": "allow"},
                                    "permissionDecisionReason": {"type": "string"},
                                    "updatedInput": {"type": "object", "required": ["command"]}
                                }
                            }
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["decision", "reason", "overwrite"],
                        "properties": {
                            "decision": {"const": "allow"},
                            "reason": {"type": "string"},
                            "overwrite": {
                                "type": "object",
                                "additionalProperties": false,
                                "required": ["CommandLine"],
                                "properties": {
                                    "CommandLine": {"type": "string"}
                                }
                            }
                        }
                    }
                ]
            },
            "run": {
                "description": "`poet-sandbox-hook run --json` and `poet-sandbox exec --json` output.",
                "type": "object",
                "additionalProperties": false,
                "required": ["exit", "exit_code", "patch", "receipt", "changes", "ignored", "policy_line", "seeds"],
                "properties": {
                    "exit": {"type": "object"},
                    "exit_code": {"type": "integer"},
                    "patch": {"type": ["string", "null"]},
                    "receipt": {"type": "string"},
                    "changes": counts.clone(),
                    "ignored": counts,
                    "policy_line": {"type": ["string", "null"]},
                    "seeds": {"type": "array", "items": seed_entry}
                }
            },
            "install": {
                "description": "`poet-sandbox-hook install --json` and `poet-sandbox-hook uninstall --json` output.",
                "type": "object",
                "additionalProperties": false,
                "required": ["settings_path", "settings_changed", "installed", "dry_run", "hook_command", "config_path", "config_created"],
                "properties": {
                    "settings_path": {"type": "string"},
                    "settings_changed": {"type": "boolean"},
                    "installed": {"type": "boolean"},
                    "dry_run": {"type": "boolean"},
                    "hook_command": {"type": ["string", "null"]},
                    "config_path": {"type": ["string", "null"]},
                    "config_created": {"type": "boolean"}
                }
            },
            "mcp_tools": mcp::tool_definitions(),
            "error": {
                "type": "object",
                "additionalProperties": false,
                "required": ["error"],
                "properties": {
                    "error": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["code", "message"],
                        "properties": {
                            "code": {"enum": codes},
                            "message": {"type": "string"}
                        }
                    }
                }
            }
        },
        "exit_codes": {
            "run": {
                "0-123": "the command's own exit code",
                "124": "the command reached its time limit or was interrupted",
                "125": "the run failed around the command: usage, no repository, no policy, poet-sandbox missing or failed",
                "126": "the command could not be started in the guest",
                "128+N": "the command ended by signal N"
            },
            "hook": {
                "0": "answered or passed",
                "1": "config or hook input invalid"
            },
            "install": {
                "0": "installed or uninstalled (or previewed with --dry-run)",
                "1": "settings or config file invalid or I/O error",
                "2": "usage error"
            }
        }
    })
}

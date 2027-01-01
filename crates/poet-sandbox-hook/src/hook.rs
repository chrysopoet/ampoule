//! `PreToolUse` hook payload parsing, target-repository resolution, claim classification, and
//! rewrite rendering.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::config::Config;
use crate::error::Error;
use crate::runner::{Host, PolicyState};
use crate::shell::{self, shell_quote};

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

pub(crate) fn subdir_detect_dirs(root: Option<&Path>, dir: &Path) -> Vec<PathBuf> {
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

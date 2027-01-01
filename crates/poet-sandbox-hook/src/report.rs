//! JSON/text report serialization and JSON Schema generation for `poet-sandbox-hook`.

use serde_json::{json, Value};

use crate::error::Error;
use crate::mcp;
use crate::runner::{Counts, Exit, RunReport, SeedStatus};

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
                "2": "usage or config error",
                "124": "the command reached its time limit or was interrupted",
                "125": "the run failed around the command: no repository, no policy, poet-sandbox missing or failed",
                "126": "the command could not be started in the guest",
                "128+N": "the command ended by signal N"
            },
            "hook": {
                "0": "answered or passed",
                "1": "hook input or I/O error",
                "2": "usage or config invalid"
            },
            "install": {
                "0": "installed or uninstalled (or previewed with --dry-run)",
                "1": "I/O error",
                "2": "usage or settings/config invalid"
            }
        }
    })
}

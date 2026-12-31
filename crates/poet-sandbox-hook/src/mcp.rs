//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for local and remote coding agents.
//!
//! Exposes poet-sandbox's sandboxed compound shell execution, workspace status inspection and patch
//! retrieval over standard newline-delimited JSON-RPC 2.0 on stdin/stdout (no external MCP SDK
//! required). All logic operates through [`Host`], so the full JSON-RPC lifecycle and every tool
//! call are tested deterministically with a fake host.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::{report_json, report_text, run, Host, PolicyState, RunRequest, Stream};

/// MCP protocol version advertised in `initialize`.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// Configuration for the MCP stdio server.
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// Default working directory when a tool call omits `dir`.
    pub default_dir: PathBuf,
    /// Directory where run patches and receipts are stored.
    pub data_dir: PathBuf,
    /// Whether automatic multi-language read-only build seeds are enabled by default.
    pub use_seeds: bool,
    /// Whether optional `condenser` output piping is enabled by default.
    pub condense: bool,
}

/// Serves newline-delimited JSON-RPC 2.0 requests from `input` to `output` until EOF.
pub fn serve(
    host: &dyn Host,
    config: &McpConfig,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> std::io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_line(host, config, trimmed) {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Handles one JSON-RPC 2.0 message line. Returns `None` for notifications (messages with no `id`).
pub fn handle_line(host: &dyn Host, config: &McpConfig, line: &str) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(jsonrpc_error(
                Value::Null,
                -32700,
                &format!("parse error: {e}"),
            ));
        }
    };
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "invalid request: message must be a JSON object",
        ));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|id| jsonrpc_error(id, -32600, "invalid request: missing method"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);

    // Notifications (no `id`) receive no response.
    let id = id?;

    match method {
        "initialize" => Some(jsonrpc_result(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "poet-sandbox-hook",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        )),
        "ping" => Some(jsonrpc_result(id, json!({}))),
        "tools/list" => Some(jsonrpc_result(id, json!({ "tools": tool_definitions() }))),
        "tools/call" => Some(handle_tool_call(host, config, id, &params)),
        other => Some(jsonrpc_error(
            id,
            -32601,
            &format!("method not found: {other}"),
        )),
    }
}

/// The JSON tool definitions advertised by `tools/list`.
pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "sandbox_exec",
            "description": "Execute a shell command (including compound pipelines with &&, |, ;, redirects and cd) inside poet-sandbox's isolated Linux VM over a copy-on-write snapshot of the repository. Uses automatic read-only build seeds for Rust, Go, Node and Python, and returns writes as a reviewable git patch with a signed receipt.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["command"],
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "Shell command line to run via sh -c inside the isolated Linux VM."
                    },
                    "dir": {
                        "type": "string",
                        "description": "Absolute path to the working directory inside the repository (defaults to the server's working directory)."
                    },
                    "allow_hosts": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Additional outbound hosts allowed for this run."
                    },
                    "use_seeds": {
                        "type": "boolean",
                        "description": "Enable automatic read-only build seeds for Rust, Go, Node and Python (default true)."
                    },
                    "condense": {
                        "type": "boolean",
                        "description": "Pipe output through condenser when available on PATH."
                    }
                }
            }
        },
        {
            "name": "sandbox_status",
            "description": "Inspect the enclosing Git repository, poet-sandbox workspace policy state and available read-only build seeds for a directory.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "dir": {
                        "type": "string",
                        "description": "Absolute directory path to inspect (defaults to the server's working directory)."
                    }
                }
            }
        },
        {
            "name": "sandbox_read_patch",
            "description": "Read a git patch produced by a previous sandbox_exec run.",
            "inputSchema": {
                "type": "object",
                "additionalProperties": false,
                "required": ["patch"],
                "properties": {
                    "patch": {
                        "type": "string",
                        "description": "Path to the patch file returned by sandbox_exec (confined to the sandbox runs directory)."
                    }
                }
            }
        }
    ])
}

fn handle_tool_call(host: &dyn Host, config: &McpConfig, id: Value, params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return jsonrpc_error(id, -32602, "invalid params: missing tool name");
    };
    let args = params
        .get("arguments")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    match name {
        "sandbox_exec" => {
            let Some(command) = args.get("command").and_then(Value::as_str) else {
                return jsonrpc_error(id, -32602, "invalid params: `command` must be a string");
            };
            let dir = match args.get("dir").and_then(Value::as_str) {
                Some(d) => PathBuf::from(d),
                None => config.default_dir.clone(),
            };
            let allow_hosts: Vec<String> = args
                .get("allow_hosts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let use_seeds = args
                .get("use_seeds")
                .and_then(Value::as_bool)
                .unwrap_or(config.use_seeds);
            let condense = args
                .get("condense")
                .and_then(Value::as_bool)
                .unwrap_or(config.condense);

            let request = RunRequest {
                dir,
                command: command.to_string(),
                data_dir: config.data_dir.clone(),
                condense,
                use_seeds,
                allow_hosts,
                zero_config: true,
            };
            let mut captured = String::new();
            match run(host, &request, &mut |stream, text| {
                let _ = stream;
                captured.push_str(text);
            }) {
                Ok(report) => {
                    let body = report.condensed.clone().unwrap_or(captured);
                    let summary = report_text(&report);
                    let text = if body.is_empty() {
                        summary
                    } else if body.ends_with('\n') {
                        format!("{body}{summary}")
                    } else {
                        format!("{body}\n{summary}")
                    };
                    let mut structured = report_json(&report);
                    if let Some(map) = structured.as_object_mut() {
                        map.insert("output".into(), Value::String(body));
                    }
                    jsonrpc_result(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": structured,
                            "isError": report.exit.code() != 0
                        }),
                    )
                }
                Err(e) => jsonrpc_result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": e.to_string() }],
                        "structuredContent": { "error": { "code": e.code(), "message": e.to_string() } },
                        "isError": true
                    }),
                ),
            }
        }
        "sandbox_status" => {
            let dir = match args.get("dir").and_then(Value::as_str) {
                Some(d) => PathBuf::from(d),
                None => config.default_dir.clone(),
            };
            let root = host.git_root(&dir);
            let policy = match &root {
                Some(r) => match host.policy(r) {
                    Ok(PolicyState::Present(p)) => {
                        json!({"state": "present", "path": p.display().to_string()})
                    }
                    Ok(PolicyState::Absent(p)) => {
                        json!({"state": "absent", "path": p.display().to_string()})
                    }
                    Ok(PolicyState::NoWorkspace) => json!({"state": "no_workspace"}),
                    Err(e) => json!({"state": "unavailable", "error": e.to_string()}),
                },
                None => json!({"state": "not_a_repository"}),
            };
            let seeds: Vec<Value> = match &root {
                Some(r) => host
                    .seeds(r)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| json!({"digest": s.digest, "label": s.label}))
                    .collect(),
                None => Vec::new(),
            };
            let structured = json!({
                "dir": dir.display().to_string(),
                "git_root": root.as_ref().map(|r| r.display().to_string()),
                "policy": policy,
                "seeds": seeds,
            });
            jsonrpc_result(
                id,
                json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&structured).expect("status is JSON")
                    }],
                    "structuredContent": structured,
                    "isError": false
                }),
            )
        }
        "sandbox_read_patch" => {
            let Some(patch_str) = args.get("patch").and_then(Value::as_str) else {
                return jsonrpc_error(id, -32602, "invalid params: `patch` must be a string");
            };
            let patch_path = PathBuf::from(patch_str);
            if !is_confined_patch_path(&config.data_dir, &patch_path) {
                return jsonrpc_result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": "patch path is outside the sandbox runs directory" }],
                        "isError": true
                    }),
                );
            }
            match host.read(&patch_path) {
                Ok(Some(bytes)) => {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    jsonrpc_result(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }),
                    )
                }
                Ok(None) => jsonrpc_result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": format!("patch not found: {}", patch_path.display()) }],
                        "isError": true
                    }),
                ),
                Err(e) => jsonrpc_result(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": e.to_string() }],
                        "isError": true
                    }),
                ),
            }
        }
        other => jsonrpc_error(id, -32602, &format!("unknown tool: {other}")),
    }
}

/// Verifies that `patch` is strictly inside `<data_dir>/runs/` with no `..` traversal and has a
/// `.patch` extension.
fn is_confined_patch_path(data_dir: &Path, patch: &Path) -> bool {
    let runs_dir = data_dir.join("runs");
    let Ok(rel) = patch.strip_prefix(&runs_dir) else {
        return false;
    };
    let mut has_component = false;
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(_) => has_component = true,
            _ => return false,
        }
    }
    has_component && patch.extension().and_then(|e| e.to_str()) == Some("patch")
}

fn jsonrpc_result(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

// Keep Stream import used cleanly in this module's doc/signature alignment.
#[allow(dead_code)]
fn _stream_used(_: Stream) {}

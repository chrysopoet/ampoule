//! The JSON Schema of every `--json` output, as `poet-sandbox schema` prints them. They are written here,
//! next to the printers in `output.rs`, and the tests check real output against them. The input
//! part holds what commands read: the policy file, the document `receipt verify` checks, and the
//! lines of `vm session`.

use serde_json::{json, Value as Json};

use crate::error::all_codes;

/// The whole document: the shared definitions, and one schema per output.
pub fn document() -> Json {
    let mut document = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "poet-sandbox JSON interface",
        "description": "Every --json output of poet-sandbox. Each output schema lives under outputs; its definitions are in $defs. `vm run` reads its policy, a TOML file, from --policy or standard input; its schema is under input. `vm session` reads its policy from --policy, and one command per line of standard input (input.vm_session_command); it writes one event per line (outputs.vm_session_event), always as JSON. `native run` starts the program given after --, a path inside --folder, in the native sandbox; with --socket NAME it may serve on a Unix socket, which it binds at the path `{socket}` stands for in its arguments, and the path to connect to is printed on standard error as it starts.",
        "input": {
            "vm_run_policy": poet_sandbox_policy::schema(),
            "receipt_verify_document": { "$ref": "#/outputs/vm_run", "description": "What `receipt verify` reads: a run's document, as `vm run --json` prints it, or the finished event of `vm session`." },
            "vm_session_command": crate::session::line_schema(),
            "toolchain_lock_file": lock_file_schema(),
        },
        "$defs": {
            "error": { "type": "object", "required": ["error"], "additionalProperties": false,
                "properties": { "error": { "type": "object", "required": ["code", "message"], "additionalProperties": false,
                    "properties": {
                        "code": { "enum": all_codes(), "description": "Stable. Scripts match this, never the message." },
                        "message": { "type": "string", "description": "For people; its wording may change." },
                    } } } },
            "changeset": {
                "type": "object", "required": ["added", "changed", "deleted"], "additionalProperties": false,
                "properties": {
                    "added": {"type": "array", "items": {"$ref": "#/$defs/change"}},
                    "changed": {"type": "array", "items": {"$ref": "#/$defs/change"}},
                    "deleted": {"type": "array", "items": {"$ref": "#/$defs/change"}}
                }
            },
            "change": {
                "type": "object", "required": ["path", "kind"], "additionalProperties": false,
                "description": "One path of a changeset and what it is: after the change when added or changed, before it when deleted.",
                "properties": {
                    "path": {"type": "string"},
                    "kind": {"enum": ["file", "symlink", "directory"]}
                }
            },
        },
        "outputs": {
            "run": run_output(),
            "exec": poet_sandbox_hook::schema()["outputs"]["run"].clone(),
            "diff": diff_output(),
            "session_checkpoint": session_checkpoint_output(),
            "session_checkpoints": session_checkpoints_output(),
            "session_rewind": session_rewind_output(),
            "swarm": swarm_output(),
            "fork": fork_output(),
            "vm_run": vm_run_output(),
            "vm_session_event": crate::session::events_schema(vm_run_output()),
            "receipt_verify": { "type": "object", "required": ["valid", "public_key", "this_users_key"], "additionalProperties": false,
                "description": "A receipt that verified. One that does not is an error, receipt_invalid, exit 3.",
                "properties": {
                    "valid": { "const": true },
                    "public_key": { "type": "string", "pattern": public_key_pattern(), "description": "The public key that signed it, in hex: the ML-DSA-65 key, then the Ed25519 key." },
                    "this_users_key": { "type": ["boolean", "null"], "description": "Whether that key is this user's, read from the secret store and never made by `receipt verify`; null on a system with no secret store yet. Whether to trust another key is the verifier's to decide." },
                } },
            "toolchain_lock": lock_schema(),
            "secret_set": { "type": "object", "required": ["name", "workspace", "replaced"], "additionalProperties": false,
                "description": "A secret kept in the system's secret store for a workspace. Its value is never printed.",
                "properties": {
                    "name": { "type": "string", "pattern": "^[A-Za-z0-9_]+$" },
                    "workspace": { "type": "string", "description": "The workspace's name." },
                    "replaced": { "type": "boolean", "description": "Whether the secret had a value, now replaced." },
                } },
            "secret_delete": { "type": "object", "required": ["name", "workspace", "deleted"], "additionalProperties": false,
                "description": "A secret of a workspace removed from the system's secret store.",
                "properties": {
                    "name": { "type": "string", "pattern": "^[A-Za-z0-9_]+$" },
                    "workspace": { "type": "string", "description": "The workspace's name." },
                    "deleted": { "type": "boolean", "description": "Whether the secret had a value, now removed; false when it had none." },
                } },
            "receipt_key": { "type": "object", "required": ["public_key"], "additionalProperties": false,
                "properties": { "public_key": { "type": "string", "pattern": public_key_pattern(), "description": "This user's public key, in hex: the ML-DSA-65 key, then the Ed25519 key." } } },
            "native_run": native_run_output(),
            "error": { "$ref": "#/$defs/error" },
        },
    });
    let path = json!({"type": "object", "required": ["path", "exists"], "additionalProperties": false,
        "description": "The workspace's policy file and whether it is there.",
        "properties": {"path": {"type": "string"}, "exists": {"type": "boolean"}}});
    let mut init = path.clone();
    init["required"] = json!([
        "path",
        "exists",
        "toolchains",
        "hosts",
        "secrets",
        "grants",
        "grants_left_out",
        "git_remote"
    ]);
    init["description"] = json!("The workspace's policy file, written, the project's toolchains it names, locked beside it, and the hosts and secrets it proposes, written commented out so none is allowed until the user removes its #.");
    init["properties"]["hosts"] = json!({"type": "array", "description": "The hosts proposed, each once, written commented out in `hosts`: not allowed.", "items": {
    "type": "object", "required": ["host", "reason", "tool", "file"], "additionalProperties": false,
    "properties": {
        "host": {"type": "string"},
        "reason": {"enum": ["registry", "git_remote"], "description": "A detected toolchain's registry, or the project's git remote."},
        "tool": {"type": ["string", "null"], "description": "The toolchain whose registry it is; null for the git remote."},
        "file": {"type": ["string", "null"], "description": "The marker file that showed the toolchain; null for the git remote."}
    }}});
    init["properties"]["secrets"] = json!({"type": "array", "description": "The secrets proposed, written commented out: a git token bound to the git host. No value is read or written.", "items": {
    "type": "object", "required": ["name", "hosts"], "additionalProperties": false,
    "properties": {"name": {"type": "string"}, "hosts": {"type": "array", "items": {"type": "string"}}}}});
    init["properties"]["grants"] = json!({"type": "array", "description": "The read-only folders proposed from the project's Cargo path dependencies, written commented out as `[[grants]]` blocks: not granted. Each is a dependency's workspace root, packed whole into the guest's world, at the place the guest resolves the dependency's path from /work.", "items": {
    "type": "object", "required": ["host", "guest", "dependency"], "additionalProperties": false,
    "properties": {
        "host": {"type": "string", "description": "The folder on the host."},
        "guest": {"type": "string", "description": "Where it is mounted in the guest."},
        "dependency": {"type": "string", "description": "The name of the first path dependency that showed it."}
    }}});
    init["properties"]["grants_left_out"] = json!({"type": "array", "description": "The folders of path dependencies that no grant is proposed for: their place in the guest is not allowed (a system folder, /work, a name the policy cannot hold) or is taken by another folder.", "items": {"type": "string"}});
    init["properties"]["git_remote"] = json!({"type": ["object", "null"], "description": "The project's git remote (origin, else the first), with no user name or password; null without one.",
    "required": ["name", "transport", "host", "https_url", "port_not_carried"], "additionalProperties": false,
    "properties": {
        "name": {"type": ["string", "null"], "description": "The remote's name, when it is letters, digits and -._."},
        "transport": {"enum": ["https", "http", "ssh", "git", "local"]},
        "host": {"type": ["string", "null"], "description": "The host proposed; null for a local remote, a host name poet-sandbox refuses, or a port the relay does not carry."},
        "https_url": {"type": ["string", "null"], "description": "The URL to use in the guest for an ssh or git remote, which the relay does not carry."},
        "port_not_carried": {"type": ["integer", "null"], "minimum": 1, "maximum": 65535, "description": "An https port other than 443, or http other than 80, which the relay does not carry."}
    }});
    init["properties"]["toolchains"] = json!({"type": "array", "items": {
    "type": "object", "required": ["toolchain", "file", "pinned"], "additionalProperties": false,
    "properties": {
        "toolchain": {"type": "string", "description": "The pack, KIND@VERSION."},
        "file": {"type": "string", "description": "The marker file that showed it, relative to the project."},
        "pinned": {"type": "boolean", "description": "True when the version is the project's own exact pin; false when the project pins none and the policy names the kind's default version."}
    }}});
    document["outputs"]["policy_init"] = init;
    document["outputs"]["policy_path"] = path;
    document["outputs"]["ready"] = json!({
        "type":"object","additionalProperties":false,
        "required":["backend","supported","component","installed","directory","workspace","policy","packs","ready","next"],
        "properties":{"backend":{"enum":["vm","native"]},"supported":{"type":"boolean"},"component":{"type":"string"},
            "installed":{"type":"boolean"},"directory":{"type":"boolean"},"workspace":{"type":["string","null"]},
            "policy":{"type":"string"},"packs":{"type":["object","null"],"additionalProperties":false,
            "properties":{"cached":{"type":"integer"},"required":{"type":"integer"}},"required":["cached","required"]},
            "ready":{"type":"boolean"},"next":{"type":"string"}}
    });
    for (name, schema) in kept_schemas().into_iter().chain(seed_schemas()) {
        document["outputs"][name] = schema;
    }
    document
}

/// The `--json` outputs of `seed make`, `seed list` and `seed delete`.
fn seed_schemas() -> Vec<(&'static str, Json)> {
    let digest = json!({"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of the seed's image, which names it; `--seed PATH=DIGEST` gives it back."});
    let bytes =
        json!({"type": "integer", "minimum": 0, "description": "The size of the seed's image."});
    let label = json!({"type": "string", "description": "The note given to `seed make --label`."});
    let path = json!({"type": "string", "description": "The folder the seed was made from, relative to the project."});
    vec![
        (
            "seed_make",
            json!({"type": "object", "required": ["digest", "bytes", "label", "path", "missing"], "additionalProperties": false,
            "properties": {
                "digest": digest,
                "bytes": bytes,
                "label": label,
                "path": path,
                "missing": {"type": "array", "items": {"type": "string"}, "description": "What `--only` named that the copy does not have under the path, so the seed does not hold it."}
            }}),
        ),
        (
            "seed_list",
            json!({"type": "object", "required": ["seeds"], "additionalProperties": false,
            "properties": {"seeds": {"type": "array", "items": {
                "type": "object", "required": ["digest", "bytes", "label", "path", "made"], "additionalProperties": false,
                "properties": {
                    "digest": digest,
                    "bytes": bytes,
                    "label": label,
                    "path": path,
                    "made": {"type": "integer", "minimum": 0, "description": "When it was made, in seconds since the Unix epoch."}
                }}}}}),
        ),
        (
            "seed_delete",
            json!({"type": "object", "required": ["deleted"], "additionalProperties": false,
            "properties": {"deleted": {"type": "string", "pattern": "^[0-9a-f]{64}$"}}}),
        ),
    ]
}

/// The `--json` output of zero-config `poet-sandbox run`: the same signed document as `vm run`, plus
/// the kept copy ID when changes were kept for `poet-sandbox diff`, `poet-sandbox apply` and `poet-sandbox
/// discard`.
fn run_output() -> Json {
    let mut doc = vm_run_output();
    doc["required"]
        .as_array_mut()
        .expect("vm_run required list")
        .push(json!("kept"));
    doc["properties"]["kept"] = json!({
        "type": ["string", "null"],
        "pattern": "^[0-9a-f]{32}$",
        "description": "The kept copy ID when pending changes (or --keep) were kept for `poet-sandbox diff`, `poet-sandbox apply` and `poet-sandbox discard`; null when --apply ran or no changes were kept."
    });
    doc
}

/// The `--json` output of `poet-sandbox diff`: the latest (or named) kept copy's changeset and unified
/// Git patch when the project is a Git repository.
fn diff_output() -> Json {
    json!({
        "type": "object",
        "required": ["id", "source", "made", "pending", "changeset", "patch"],
        "additionalProperties": false,
        "description": "Pending changes of the latest kept copy for the project (or an explicit ID), with a unified Git patch when available.",
        "properties": {
            "id": {"type": ["string", "null"], "pattern": "^[0-9a-f]{32}$", "description": "The kept copy ID, or null when no pending copy exists for the project."},
            "source": {"type": "string", "description": "The project folder the copy was made from."},
            "made": {"type": ["integer", "null"], "minimum": 0, "description": "When the copy was kept, in seconds since the Unix epoch, or null when none exists."},
            "pending": {"type": "integer", "minimum": 0, "description": "How many changes are selected."},
            "changeset": {"$ref": "#/$defs/changeset"},
            "patch": {"type": ["string", "null"], "description": "Unified Git patch against the copy's base commit, or null with --stat, outside Git, or with no pending changes."}
        }
    })
}

fn checkpoint_item_schema() -> Json {
    json!({
        "type": "object",
        "required": ["name", "made", "pending"],
        "additionalProperties": false,
        "properties": {
            "name": {"type": "string", "pattern": poet_sandbox::CHECKPOINT_NAME_PATTERN},
            "made": {"type": "integer", "minimum": 0, "description": "When the checkpoint was saved, in seconds since the Unix epoch."},
            "pending": {"type": "integer", "minimum": 0, "description": "How many pending workspace changes the checkpoint holds."}
        }
    })
}

/// The `--json` output of `poet-sandbox session checkpoint`.
fn session_checkpoint_output() -> Json {
    json!({
        "type": "object",
        "required": ["id", "source", "checkpoint"],
        "additionalProperties": false,
        "description": "A named layer checkpoint saved on a kept copy.",
        "properties": {
            "id": {"type": "string", "pattern": "^[0-9a-f]{32}$"},
            "source": {"type": "string"},
            "checkpoint": checkpoint_item_schema()
        }
    })
}

/// The `--json` output of `poet-sandbox session checkpoints`.
fn session_checkpoints_output() -> Json {
    json!({
        "type": "object",
        "required": ["id", "source", "checkpoints"],
        "additionalProperties": false,
        "description": "Checkpoints saved on the latest kept copy for the project (or an explicit ID).",
        "properties": {
            "id": {"type": ["string", "null"], "pattern": "^[0-9a-f]{32}$"},
            "source": {"type": "string"},
            "checkpoints": {"type": "array", "items": checkpoint_item_schema()}
        }
    })
}

/// The `--json` output of `poet-sandbox session rewind`.
fn session_rewind_output() -> Json {
    json!({
        "type": "object",
        "required": ["id", "source", "checkpoint", "pending", "changeset"],
        "additionalProperties": false,
        "description": "Result of rewinding a kept copy's layer to a saved checkpoint, undoing subsequent filesystem writes.",
        "properties": {
            "id": {"type": "string", "pattern": "^[0-9a-f]{32}$"},
            "source": {"type": "string"},
            "checkpoint": checkpoint_item_schema(),
            "pending": {"type": "integer", "minimum": 0},
            "changeset": {"$ref": "#/$defs/changeset"}
        }
    })
}

/// The `--json` output of `poet-sandbox swarm`.
fn swarm_output() -> Json {
    let run = vm_run_output();
    let outcome = run["properties"]["outcome"].clone();
    let usage = run["properties"]["usage"].clone();
    let receipt = run["properties"]["receipt"].clone();
    let signature = run["properties"]["signature"].clone();
    json!({
        "type": "object",
        "required": ["source_digest", "kept_memory_bytes", "writable", "elapsed_ms", "clones"],
        "additionalProperties": false,
        "description": "Parallel warm-world clones run by `poet-sandbox swarm`, each with its outcome, usage, changeset and signed receipt.",
        "properties": {
            "source_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
            "kept_memory_bytes": {"type": "integer", "minimum": 0},
            "writable": {"type": "boolean"},
            "elapsed_ms": {"type": "integer", "minimum": 0},
            "clones": {
                "type": "array",
                "items": {
                    "oneOf": [
                        {
                            "type": "object",
                            "required": ["index", "input", "outcome", "usage", "changeset", "receipt", "signature"],
                            "additionalProperties": false,
                            "properties": {
                                "index": {"type": "integer", "minimum": 0},
                                "input": {"type": "string"},
                                "outcome": outcome,
                                "usage": usage,
                                "changeset": {"$ref": "#/$defs/changeset"},
                                "receipt": receipt,
                                "signature": signature
                            }
                        },
                        {
                            "type": "object",
                            "required": ["index", "input", "error"],
                            "additionalProperties": false,
                            "properties": {
                                "index": {"type": "integer", "minimum": 0},
                                "input": {"type": "string"},
                                "error": {
                                    "type": "object",
                                    "required": ["code", "message"],
                                    "additionalProperties": false,
                                    "properties": {
                                        "code": {"type": "string"},
                                        "message": {"type": "string"}
                                    }
                                }
                            }
                        }
                    ]
                }
            }
        }
    })
}

/// The `--json` output of `poet-sandbox fork`.
fn fork_output() -> Json {
    let run = vm_run_output();
    let outcome = run["properties"]["outcome"].clone();
    let usage = run["properties"]["usage"].clone();
    let receipt = run["properties"]["receipt"].clone();
    let signature = run["properties"]["signature"].clone();
    json!({
        "type": "object",
        "required": ["source_digest", "kept_memory_bytes", "writable", "fork", "matched", "reason", "elapsed_ms", "outcome", "usage", "changeset", "receipt", "signature"],
        "additionalProperties": false,
        "description": "Result of speculatively forking a warm world with `poet-sandbox fork` and adopting it against the actual call.",
        "properties": {
            "source_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
            "kept_memory_bytes": {"type": "integer", "minimum": 0},
            "writable": {"type": "boolean"},
            "fork": {"type": "integer", "minimum": 1},
            "matched": {"type": "boolean"},
            "reason": {"enum": ["call", "stale", null]},
            "elapsed_ms": {"type": "integer", "minimum": 0},
            "outcome": {"oneOf": [outcome, {"type": "null"}]},
            "usage": {"oneOf": [usage, {"type": "null"}]},
            "changeset": {"oneOf": [{"$ref": "#/$defs/changeset"}, {"type": "null"}]},
            "receipt": {"oneOf": [receipt, {"type": "null"}]},
            "signature": {"oneOf": [signature, {"type": "null"}]}
        }
    })
}

/// The `--json` output of `vm run`: the outcome, the changes, the receipt,
/// and whether they were applied. The receipt holds no secret value.
fn vm_run_output() -> Json {
    json!({
        "type": "object",
        "required": ["outcome", "changeset", "receipt", "signature", "applied", "policy_line", "usage"],
        "additionalProperties": false,
        "properties": {
            "outcome": {"type": "object", "required": ["exit", "stdout", "stderr", "truncated"], "additionalProperties": false, "properties": {
                "exit": {"description": "How the command ended: {code}, {signal}, {timed_out: true}, {not_started: reason}."},
                "stdout": {"type": "string"},
                "stderr": {"type": "string"},
                "truncated": {"type": "boolean"}
            }},
            "changeset": {"$ref": "#/$defs/changeset"},
            "usage": {"type": "object", "required": ["peak_memory_bytes", "peak_footprint_bytes", "group_peak_memory_bytes", "group_peak_footprint_bytes", "world_peak_memory_bytes"], "additionalProperties": false,
                "description": "The memory the world held, from its boot until it was stopped, read from the process that holds it. Not in the receipt.",
                "properties": {
                    "peak_memory_bytes": {"type": ["integer", "null"], "minimum": 0, "description": "The largest resident memory of the process that holds the world. Null when the system no longer gives it once that process has ended."},
                    "peak_footprint_bytes": {"type": ["integer", "null"], "minimum": 0, "description": "macOS: its lifetime peak physical footprint, which counts the guest's memory that resident memory leaves out. Null elsewhere."},
                    "group_peak_memory_bytes": {"type": ["integer", "null"], "minimum": 0, "description": "Linux and Windows: the sum of the peak resident memory of its group's processes at the stop. Null on macOS."},
                    "group_peak_footprint_bytes": {"type": ["integer", "null"], "minimum": 0, "description": "macOS: the sum of the lifetime peak footprints of its group's processes at the stop. Null elsewhere."},
                    "world_peak_memory_bytes": {"type": ["integer", "null"], "minimum": 0, "description": "The most memory the world itself held at once over its commands, apart from the process that holds it, as belljar reports it."}
                }},
            "receipt": {"type": "object", "additionalProperties": false, "properties": {
                "image_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of the root image the world ran over: potion's userland pack."},
                "grants": {"type": "array", "description": "The folders the guest had, the workspace first, each a live share.", "items": {"type": "object", "required": ["host", "guest", "access"], "additionalProperties": false, "properties": {
                    "host": {"type": "string"},
                    "guest": {"type": "string"},
                    "access": {"enum": ["ro", "rw"]}
                }}},
                "hosts":{"type": "array", "items": {"type": "string"}},
                "bindings": {"type": "array"},
                "decisions": boundary_log(),
                "changeset": {"type": "object"},
                "checks": {"type": "object"},
                "ports": {"type": "array", "description": "The host ports the guest could reach.", "items": {"type": "integer", "minimum": 1, "maximum": 65535}},
                "sockets": {"type": "array", "description": "The host sockets the guest could reach, each at its port.", "items": {"type": "object", "required": ["path", "port"], "additionalProperties": false, "properties": {
                    "path": {"type": "string"},
                    "port": {"type": "integer", "minimum": 1, "maximum": 65535}
                }}},
                "toolchains": {"type": "array", "description": "The toolchain packs the guest mounted, each as a read-only disk.", "items": {"type": "object", "required": ["tool", "version", "digest", "image_digest"], "additionalProperties": false, "properties": {
                    "tool": {"type": "string", "description": "The kind of the pack, as potion names it."},
                    "version": {"type": "string"},
                    "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "potion's digest of the pack, which the lock names."},
                    "image_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of the pack's disk image, which the guest ran."}
                }}},
                "seeds": {"type": "array", "description": "The seeds the guest was shown, each read only at its path; what the guest wrote there was never applied.", "items": {"type": "object", "required": ["path", "digest"], "additionalProperties": false, "properties": {
                    "path": {"type": "string", "description": "Where the guest saw it, relative to the project."},
                    "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of the seed's image, checked before the world started."}
                }}},
                "ignored": {"type": "object", "required": ["added", "changed", "deleted"], "additionalProperties": false,
                    "description": "How many changes were left out of the review, and not applied: the project's ignore files cover them, and the policy's review list does not name them.",
                    "properties": {
                        "added": {"type": "integer", "minimum": 0},
                        "changed": {"type": "integer", "minimum": 0},
                        "deleted": {"type": "integer", "minimum": 0}
                    }},
                "commands": {"type": "array", "description": "Every command, in order.", "items": {"type": "object", "required": ["argv", "exit"], "additionalProperties": false, "properties": {
                    "argv": {"type": "array", "items": {"type": "string"}},
                    "exit": {"description": "How it ended: {code}, {signal}, {timed_out: true}, {interrupted: true}, {not_started: reason}."}
                }}},
                "policy": {"enum": ["file", "standard_input", "workspace", "default", null], "description": "Where the policy was read from: a file given with --policy, standard input, the workspace's policy, or the default."},
                "applied": {"type": "array", "items": {"$ref": "#/$defs/change"}, "description": "The paths applied to the project during the session, through `poet-sandbox kept apply` or a library handle, in order."},
                "discarded": {"type": "array", "items": {"$ref": "#/$defs/change"}, "description": "The paths discarded in the copy during the session, in order."},
                "clone_of": {"type": ["string", "null"], "pattern": "^[0-9a-f]{64}$", "description": "For a clone of a swarm, the SHA-256 of the kept state it went on from; null for a run or a sandbox session."}
            }},
            "signature": {"type": "object", "required": ["algorithm", "public_key", "value"], "additionalProperties": false,
                "description": "The signature of the receipt's canonical bytes with the user's key, Ed25519 and ML-DSA-65 together; `receipt verify` checks it, and both parts must verify.",
                "properties": {
                    "algorithm": {"const": poet_sandbox_receipt::ALGORITHM},
                    "public_key": {"type": "string", "pattern": public_key_pattern(), "description": "The ML-DSA-65 public key, then the Ed25519 public key, in hex."},
                    "value": {"type": "string", "pattern": format!("^[0-9a-f]{{{}}}$", 2 * poet_sandbox_receipt::SIGNATURE_BYTES), "description": "The ML-DSA-65 signature, then the Ed25519 signature, in hex."},
                }},
            "applied": {"type": "boolean"},
            "policy_line": {"type": ["string", "null"], "description": "The policy's hosts line with every host the run refused added, to put in place of the policy's; null when it refused none a line can allow."}
        }
    })
}

/// The schema of the answer, for `poet-sandbox schema`.
fn lock_schema() -> Json {
    json!({
        "type": "object",
        "required": ["lock", "packs"],
        "additionalProperties": false,
        "description": "What `toolchain lock` did: the lock file beside the policy, and each pack asked for.",
        "properties": {
            "lock": {"type": "string", "description": "The lock file's path: the policy file's, with the extension `lock`."},
            "packs": {"type": "array", "items": {
                "type": "object",
                "required": ["kind", "version", "arch", "digest", "image_digest", "source"],
                "additionalProperties": false,
                "properties": {
                    "kind": {"enum": ["rust", "node", "go", "python", "userland"]},
                    "version": {"type": "string"},
                    "arch": {"enum": ["aarch64", "x86_64"]},
                    "digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "potion's digest of the pack, which the lock names."},
                    "image_digest": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of the pack's disk image on this machine."},
                    "source": {"enum": ["locked", "kept"], "description": "locked: built on this machine and written to the lock now; kept: the lock named it and this machine kept it, so nothing was built."}
                }
            }}
        }
    })
}

/// The lock file as an input, for `poet-sandbox schema`: what a run reads beside the policy.
fn lock_file_schema() -> Json {
    json!({
        "type": "string",
        "description": "The lock file beside a policy file (its path with the extension `lock`), written by a run or by `toolchain lock` and never by hand: potion's lock, TOML with `lock = 1` and one `[[pack]]` table for each kind and architecture, with `kind`, `version`, `arch` and `digest` (potion's digest of the pack, 64 lowercase hex digits). A run builds a pack the lock names only when this machine does not keep it, and refuses one that builds with another digest.",
    })
}

/// The pattern of a receipt's public key in hex, from the receipt crate's length.
fn public_key_pattern() -> String {
    format!(
        "^[0-9a-f]{{{}}}$",
        2 * poet_sandbox_receipt::PUBLIC_KEY_BYTES
    )
}

/// The schemas of the `--json` outputs of `kept`, by name.
fn kept_schemas() -> Vec<(&'static str, Json)> {
    let changeset = json!({"$ref": "#/$defs/changeset"});
    let info = json!({
        "type": "object",
        "required": ["id", "source", "made", "pending"],
        "additionalProperties": false,
        "properties": {
            "id": {"type": "string", "pattern": "^[0-9a-f]{32}$"},
            "source": {"type": "string", "description": "The folder it is a copy of: the project it was made from."},
            "made": {"type": "integer", "minimum": 0, "description": "When it was kept, in seconds since the Unix epoch."},
            "pending": {"type": "integer", "minimum": 0, "description": "How many changes it holds that its source does not."}
        }
    });
    let mut show = info.clone();
    show["required"]
        .as_array_mut()
        .expect("the info schema above lists its required fields")
        .push(json!("changeset"));
    show["properties"]["changeset"] = changeset.clone();
    vec![
        (
            "kept_list",
            json!({"type": "object", "required": ["kept"], "additionalProperties": false,
            "properties": {"kept": {"type": "array", "items": info}}}),
        ),
        ("kept_show", show),
        (
            "kept_preview",
            json!({
                "type":"object","additionalProperties":false,
                "required":["id","source","made","pending","effect","operation","paths","selection","entries"],
                "properties":{
                    "id":{"type":"string"},"source":{"type":"string"},"made":{"type":"integer"},"pending":{"type":"integer"},
                    "effect":{"type":"string"},"operation":{"enum":["apply","discard","delete"]},
                    "paths":{"type":"array","items":{"type":"string"}},"selection":changeset,
                    "entries":{"type":"array","items":{"type":"object","required":["path","stamp"],"additionalProperties":false,
                        "properties":{"path":{"type":"string"},"stamp":{"type":["null","array"],"minItems":3,"maxItems":3,
                            "prefixItems":[{"type":"string"},{"type":"integer"},{"type":"integer"}]}}}}
                }
            }),
        ),
        (
            "kept_apply",
            json!({"type": "object", "required": ["applied", "refused"], "additionalProperties": false,
            "properties": {
                "applied": changeset,
                "status":{"enum":["partial","refused"]},
                "remaining":{"type":"array","items":{"type":"string"}},
                "inspect":{"type":"string"},
                "refused": {"type": "array", "description": "The paths not written, in path order, each with the code that kept it. The command exits 2 when there is one.", "items": {
                    "type": "object", "required": ["path", "code", "message"], "additionalProperties": false,
                    "properties": {
                        "path": {"type": "string"},
                        "code": {"enum": ["workspace_changed", "change_moved"]},
                        "message": {"type": "string", "description": "For people; its wording may change."}
                    }
                }}
            }}),
        ),
        (
            "kept_discard",
            json!({"type": "object", "required": ["discarded", "skipped"], "additionalProperties": false,
            "properties": {
                "discarded": changeset,
                "skipped": {"type": "array", "items": {"type": "string"}, "description": "The conflicts left, in path order: changed on both sides, and not named. The command exits 2 when there is one."}
            }}),
        ),
        (
            "kept_patch",
            json!({"oneOf": [
                {"type": "object", "required": ["patch"], "additionalProperties": false,
                 "properties": {"patch": {"type": "string", "description": "The changes as a git patch against the base commit, for `git apply`."}}},
                {"type": "object", "required": ["written", "bytes"], "additionalProperties": false,
                 "properties": {"written": {"type": "string"}, "bytes": {"type": "integer", "minimum": 0}}}
            ]}),
        ),
        (
            "kept_branch",
            json!({"type": "object", "required": ["branch", "commit"], "additionalProperties": false,
            "properties": {
                "branch": {"type": "string"},
                "commit": {"type": "string", "pattern": "^[0-9a-f]{40,64}$", "description": "The commit made on the base commit, in the project's repository."}
            }}),
        ),
        (
            "kept_delete",
            json!({"type": "object", "required": ["deleted"], "additionalProperties": false,
            "properties": {"deleted": {"type": "string", "pattern": "^[0-9a-f]{32}$"}}}),
        ),
    ]
}

/// The schema of the receipt's boundary log: a touchmark chain record of the run's network
/// decisions.
fn boundary_log() -> Json {
    json!({"type": "object", "required": ["form", "events", "count", "head", "seal"], "additionalProperties": false,
    "description": "The boundary log: every network decision of the run, in order, as a touchmark chain sealed with the key that signed the receipt. Each event's link is the SHA-512 of the link before it (64 zero bytes for the first) and the event's canonical bytes; `head` is the last link, and the seal signs `count` and `head`. `receipt verify` checks it before the signature, and names the first decision that differs.",
    "properties": {
        "form": {"const": "touchmark-chain-1"},
        "events": {"type": "array", "items": {"type": "object", "required": ["event", "link"], "additionalProperties": false, "properties": {
            "event": {"type": "object", "required": ["host", "port", "path", "allowed", "allowed_by", "address", "substitutions"], "additionalProperties": false, "properties": {
                "host": {"type": "string"},
                "port": {"type": "integer", "minimum": 0, "maximum": 65535},
                "path": {"type": "string"},
                "allowed": {"type": "boolean"},
                "allowed_by": {"type": ["string", "null"], "description": "The policy's entry that allowed the host: a name or a pattern."},
                "address": {"type": ["string", "null"], "description": "The address it connected to."},
                "substitutions": {"type": "integer", "minimum": 0, "description": "How many placeholders were replaced by a secret's value."}
            }},
            "link": {"type": "string", "pattern": "^[0-9a-f]{128}$"}
        }}},
        "count": {"type": "integer", "minimum": 0},
        "head": {"type": "string", "pattern": "^[0-9a-f]{128}$"},
        "seal": {"type": "object", "required": ["algorithm", "public_key", "value"], "additionalProperties": false, "properties": {
            "algorithm": {"const": poet_sandbox_receipt::ALGORITHM},
            "public_key": {"type": "string", "pattern": public_key_pattern()},
            "value": {"type": "string", "pattern": format!("^[0-9a-f]{{{}}}$", 2 * poet_sandbox_receipt::SIGNATURE_BYTES)}
        }}
    }})
}

/// The schema of `native run --json`.
fn native_run_output() -> Json {
    json!({
        "type": "object",
        "required": [
            "exit_code",
            "peak_memory_bytes",
            "peak_footprint_bytes",
            "group_peak_footprint_bytes",
            "group_peak_memory_bytes",
            "stderr_tail",
            "gpu",
            "socket"
        ],
        "additionalProperties": false,
        "description": "How a program run by `native run` ended.",
        "properties": {
            "exit_code": { "type": ["integer", "null"], "description": "The program's exit code; null when a signal ended it." },
            "peak_memory_bytes": { "type": ["integer", "null"], "minimum": 0, "description": "The largest resident memory of the program's own process, in bytes: the helper becomes the program. Null when the system no longer gives it once the program has ended." },
            "peak_footprint_bytes": { "type": ["integer", "null"], "minimum": 0, "description": "macOS: the lifetime peak physical footprint of the program's own process, which counts the GPU memory it held. Null elsewhere." },
            "group_peak_footprint_bytes": { "type": ["integer", "null"], "minimum": 0, "description": "macOS: the sum of the lifetime peak physical footprints of the processes of the program's group at its stop. Null elsewhere." },
            "group_peak_memory_bytes": { "type": ["integer", "null"], "minimum": 0, "description": "Linux and Windows: the sum of the lifetime peak resident memory of the group's processes at its stop. Null on macOS." },
            "stderr_tail": { "type": "string", "description": "The last 64 KiB at most of the program's standard error, as UTF-8 with invalid bytes replaced." },
            "gpu": {
                "type": "object",
                "required": ["granted", "enforced"],
                "additionalProperties": false,
                "description": "The GPU grant: a grant, and whether it is a guarantee.",
                "properties": {
                    "granted": { "type": "boolean", "description": "Whether the caller granted the GPU, with --gpu." },
                    "enforced": { "type": "boolean", "description": "Whether the system can withhold the GPU, so the grant holds: true on Linux, false on macOS, whose App Sandbox gives every program the GPU." }
                }
            },
            "socket": {
                "type": "object",
                "required": ["granted", "enforced", "path"],
                "additionalProperties": false,
                "description": "The socket grant: a grant, whether a program without one is kept from making one, and the path a caller connected to.",
                "properties": {
                    "granted": { "type": "boolean", "description": "Whether the caller named a socket, with --socket." },
                    "enforced": { "type": "boolean", "description": "Whether the system keeps a program without --socket from making a socket in its own folder: true on Linux, false on macOS." },
                    "path": { "type": ["string", "null"], "description": "The path a caller connects to: a link in an owner-only folder to the socket the program binds. Null without --socket." }
                }
            }
        }
    })
}

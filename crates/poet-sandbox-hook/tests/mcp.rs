use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};

use poet_sandbox_hook::mcp::{handle_line, serve, McpConfig, PROTOCOL_VERSION};
use poet_sandbox_hook::{
    Counts, Error, Exit, Finished, Host, PolicyState, Seed, SeedRequest, SessionEvent,
    SessionRequest, Stream,
};
use serde_json::{json, Value};

struct McpFakeHost {
    files: RefCell<BTreeMap<PathBuf, Vec<u8>>>,
}

impl McpFakeHost {
    fn new() -> Self {
        Self {
            files: RefCell::new(BTreeMap::new()),
        }
    }
}

impl Host for McpFakeHost {
    fn git_root(&self, dir: &Path) -> Option<PathBuf> {
        Some(dir.to_path_buf())
    }
    fn policy(&self, _root: &Path) -> Result<PolicyState, Error> {
        Ok(PolicyState::Present(PathBuf::from("/ws/policy.toml")))
    }
    fn session(
        &self,
        _request: &SessionRequest,
        event: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), Error> {
        event(SessionEvent::Output(Stream::Stdout, "all green\n".into()));
        event(SessionEvent::Exited(Exit::Code(0)));
        event(SessionEvent::Finished(Finished {
            kept: Some("0123456789abcdef0123456789abcdef".into()),
            changes: Counts {
                added: 1,
                changed: 0,
                deleted: 0,
            },
            paths: BTreeSet::from(["hello.txt".to_string()]),
            ignored: Counts::default(),
            policy_line: None,
            receipt: r#"{"receipt":{},"signature":{}}"#.into(),
        }));
        Ok(())
    }
    fn patch(
        &self,
        _kept: &str,
        out: &Path,
        _paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Error> {
        self.files.borrow_mut().insert(
            out.to_path_buf(),
            b"diff --git a/hello.txt b/hello.txt\n+hi\n".to_vec(),
        );
        Ok(BTreeSet::new())
    }
    fn delete_kept(&self, _kept: &str) -> Result<(), Error> {
        Ok(())
    }
    fn condense(&self, _command: &str, _output: &str, _full: &Path) -> Option<String> {
        None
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
        Ok(vec![])
    }
    fn seeds(&self, _root: &Path) -> Result<Vec<Seed>, Error> {
        Ok(vec![Seed {
            digest: "a".repeat(64),
            label: "poet-sandbox-seed/rust-seed-2/cargo/repo/1234".into(),
        }])
    }
    fn make_seed(&self, _request: &SeedRequest) -> Result<Seed, Error> {
        unreachable!()
    }
    fn delete_seed(&self, _root: &Path, _digest: &str) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn full_mcp_lifecycle_and_patch_confinement() {
    let host = McpFakeHost::new();
    let cfg = McpConfig {
        default_dir: PathBuf::from("/repo"),
        data_dir: PathBuf::from("/data"),
        use_seeds: false,
        condense: false,
    };

    let input = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}).to_string(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string(),
        json!({"jsonrpc":"2.0","id":2,"method":"ping"}).to_string(),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}).to_string(),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"sandbox_status","arguments":{}}}).to_string(),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"sandbox_exec","arguments":{"command":"echo hi && true"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"sandbox_read_patch","arguments":{"patch":"/data/runs/0123456789abcdef0123456789abcdef/changes.patch"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"sandbox_read_patch","arguments":{"patch":"/data/runs/../secret.txt"}}}).to_string(),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"sandbox_read_patch","arguments":{"patch":"/etc/passwd"}}}).to_string(),
    ]
    .join("\n")
        + "\n";

    let mut out = Vec::new();
    serve(&host, &cfg, &mut Cursor::new(input.as_bytes()), &mut out).unwrap();
    let responses: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();

    // 8 requests, 1 notification -> 8 responses.
    assert_eq!(responses.len(), 8);
    assert_eq!(responses[0]["result"]["protocolVersion"], PROTOCOL_VERSION);
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[2]["result"]["tools"].as_array().unwrap().len(), 3);
    assert_eq!(
        responses[3]["result"]["structuredContent"]["policy"]["state"],
        "present"
    );
    assert_eq!(responses[4]["result"]["isError"], false);
    assert!(responses[4]["result"]["structuredContent"]["patch"]
        .as_str()
        .unwrap()
        .ends_with("changes.patch"));
    assert_eq!(responses[5]["result"]["isError"], false);
    assert!(responses[5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("+hi"));
    // Path traversal and out-of-directory reads must be rejected.
    assert_eq!(responses[6]["result"]["isError"], true);
    assert_eq!(responses[7]["result"]["isError"], true);
}

#[test]
fn mcp_reports_standard_jsonrpc_error_codes() {
    let host = McpFakeHost::new();
    let cfg = McpConfig {
        default_dir: PathBuf::from("/repo"),
        data_dir: PathBuf::from("/data"),
        use_seeds: false,
        condense: false,
    };

    assert_eq!(
        handle_line(&host, &cfg, "not json").unwrap()["error"]["code"],
        -32700
    );
    assert_eq!(
        handle_line(&host, &cfg, "[]").unwrap()["error"]["code"],
        -32600
    );
    assert_eq!(
        handle_line(
            &host,
            &cfg,
            r#"{"jsonrpc":"2.0","id":1,"method":"unknown"}"#
        )
        .unwrap()["error"]["code"],
        -32601
    );
    assert_eq!(
        handle_line(
            &host,
            &cfg,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"sandbox_exec","arguments":{}}}"#
        )
        .unwrap()["error"]["code"],
        -32602
    );
}

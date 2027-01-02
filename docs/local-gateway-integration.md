# Local Agent UI & Model Gateway Integration

Local AI control panels, coding-agent UIs, and local HTTP model gateways can delegate shell tool calls to `poet-sandbox` with **zero runtime coupling** by speaking standard MCP JSON-RPC 2.0 over stdio or by routing shell calls through `poet-sandbox-hook`.

Every tool call runs inside a copy-on-write snapshot of the repository with default-deny outbound networking enforced by `poet-proxy` and a cryptographically signed receipt (`Ed25519` + `ML-DSA-65`) covering the changeset and sealed network boundary log.

## Mode A: MCP Stdio Server (Recommended for Local Agent UIs)

Configure the UI or gateway's MCP tool runner to launch `poet-sandbox-hook mcp`:

```json
{
  "mcpServers": {
    "poet-sandbox": {
      "command": "poet-sandbox-hook",
      "args": ["mcp", "--dir", "/path/to/workspace"]
    }
  }
}
```

Exposed tools (`tools/list`):

- `sandbox_status`: inspects the enclosing Git repository, workspace policy state, and available read-only build seeds.
- `sandbox_exec`: executes compound shell pipelines (`&&`, `|`, `;`, redirects, `cd`) inside the isolated VM copy, returning stdout/stderr, `changes`, a confined `patch` path (`changes.patch`), and a signed `receipt` path (`receipt.json`).
- `sandbox_read_patch`: reads a patch produced by `sandbox_exec` (strictly confined to the sandbox runs directory; path traversal and out-of-directory paths are rejected).

## Mode B: PreToolUse Hook or Direct Exec

For gateways that invoke shell commands directly without an MCP client:

```sh
# Install hook configuration idempotently into a local agent settings file
poet-sandbox-hook install --settings .agent/settings.local.json --dry-run

# Or wrap a single compound command directly
poet-sandbox exec -- "cargo test --quiet"
```

## Egress Allowlists, Secret Placeholders, and Receipt Verification

1. **Allowlist only the local gateway or API hosts needed** in the workspace policy (`poet-sandbox policy path`):

   ```toml
   hosts = ["model-gateway.local"]

   [[secrets]]
   name = "GATEWAY_TOKEN"
   hosts = ["model-gateway.local"]
   ```

2. **Store secrets on the host** (`poet-sandbox secret set GATEWAY_TOKEN`): the guest receives only the fixed placeholder (`poet-sandbox-placeholder-GATEWAY_TOKEN`). `poet-proxy` substitutes the real value on the wire strictly for matching allowed hosts and denies any non-allowlisted host with HTTP `403` (`egress_denied`).
3. **Verify signed receipts** after every run (`poet-sandbox receipt verify <receipt.json>` or `poet_sandbox_receipt::verify`): verifies both the dual signature and the hash-chained network boundary log (`decisions`) without exposing any secret values.

## Contract Verification

End-to-end offline verification (no external UI or live network required) lives in [local_gateway_bridge.rs](../crates/poet-sandbox-consumer/tests/local_gateway_bridge.rs):

```sh
cargo test --manifest-path Cargo.toml -p poet-sandbox-consumer --test local_gateway_bridge
```

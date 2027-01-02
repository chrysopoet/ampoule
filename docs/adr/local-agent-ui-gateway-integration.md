+++
id = "chrysopoet/sandbox/local-agent-ui-gateway-integration"
area = "product"
needs = []

[[claim]]
id = "c1"
text = "poet-sandbox (via poet-sandbox-hook MCP/exec mode) and poet-proxy compose cleanly with local agent UIs and HTTP model gateways without runtime coupling, enforcing blocked-host denial, secret placeholder substitution, CoW changeset capture, and signed receipts."
check = "command cargo test --quiet --manifest-path Cargo.toml -p poet-sandbox-consumer --test local_gateway_bridge && cargo test --quiet --manifest-path Cargo.toml -p poet-sandbox-hook --test mcp"
+++
# Turnkey VM Sandboxing and Egress Proxy Integration for Local Agent UIs

## Current State

Local AI control panels and agent UIs (such as Local Studio and local model shims) simplify launching models and driving coding threads, but typically run agent shell commands directly on the host without VM isolation, egress allowlists, or cryptographic receipts.

- **UI-agnostic MCP/exec + `poet-proxy` integration (`c1`, implemented):**
  - [local-gateway-integration.md](../local-gateway-integration.md) documents zero-coupling integration via `poet-sandbox-hook mcp` (newline-delimited JSON-RPC 2.0 stdio), `poet-sandbox-hook hook` / `poet-sandbox exec`, host-bound placeholder secret substitution (`poet-sandbox-placeholder-<NAME>`), and signed receipt verification.
  - `crates/poet-sandbox-consumer/tests/local_gateway_bridge.rs` exercises a mock local gateway driving `poet-sandbox-hook` MCP and PreToolUse hook modes over real `poet-sandbox` + `DiskCloner` + `poet-proxy` (`RelayEgress`) + `poet-sandbox-receipt` (`Ed25519` + `ML-DSA-65`), verifying blocked-host `403 egress_denied`, upstream secret placeholder substitution without guest or receipt leakage, CoW changeset isolation, patch-read confinement, and tamper detection on the sealed boundary log.

## Rationale & Trade-offs

Exposing a minimal, UI-agnostic MCP/exec + `poet-proxy` integration contract lets external local agent UIs adopt `poet-sandbox` isolation while keeping `poet-sandbox` zero-coupled to any third-party frontend.

## Verification

- `c1`: verified by offline end-to-end contract tests in `crates/poet-sandbox-consumer/tests/local_gateway_bridge.rs` and MCP lifecycle tests in `crates/poet-sandbox-hook/tests/mcp.rs`.

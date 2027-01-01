+++
id = "chrysopoet/sandbox/local-agent-ui-gateway-integration"
area = "product"
needs = []

[[claim]]
id = "c1"
text = "poet-sandbox (via ampoule-hook MCP/exec mode) and poet-proxy compose cleanly with local agent UIs and HTTP model gateways without runtime coupling, enforcing blocked-host denial, secret placeholder substitution, CoW changeset capture, and signed receipts."
+++
# Turnkey VM Sandboxing and Egress Proxy Integration for Local Agent UIs

## Current State

Local AI control panels and agent UIs (such as Local Studio and local model shims) simplify launching models and driving coding threads, but typically run agent shell commands directly on the host without VM isolation, egress allowlists, or cryptographic receipts.

## Rationale & Trade-offs

Exposing a minimal, UI-agnostic MCP/exec + `poet-proxy` integration contract lets external local agent UIs adopt `poet-sandbox` isolation while keeping `poet-sandbox` zero-coupled to any third-party frontend.

## Verification

- `c1`: delivered by `chrysopoet/sandbox/local-studio-mcp-and-hook-bridge`.

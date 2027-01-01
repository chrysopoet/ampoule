# State: src

Stage: public.

## Goals
- `chrysopoet/sandbox/local-agent-ui-gateway-integration`: Provide turnkey VM sandboxing and egress-proxy integration for local AI agent UIs and gateways (0/1 gates)

## Architecture
- `chrysopoet/sandbox/belljar-runner-and-packs` [design]: Process-VM Runner, Consolidated Toolchain Packs, and Single-Clone Builds — `poet-sandbox`'s VM sandbox runs exclusively on `poet-vm` (`poet-sandbox-engine`), with all microVM/`libkrun`/guest-agent/custom-guest-image code deleted and all dependencies pi...
- `chrysopoet/sandbox/local-agent-ui-gateway-integration` [product]: Turnkey VM Sandboxing and Egress Proxy Integration for Local Agent UIs — Local AI control panels and agent UIs (such as Local Studio and local model shims) simplify launching models and driving coding threads, but typically run agent shell commands d...
- `chrysopoet/sandbox/sandbox-architecture` [product]: Sandbox Architecture, Policy, Receipts, Channels, and Cross-Platform Contracts — `poet-sandbox` confines untrusted commands and host-native engines behind one default-deny policy format, one signed receipt format, and a clean ports-and-adapters Rust workspace:
- `chrysopoet/sandbox/swarms-forks-and-checkpoints` [design]: Warm-World Swarms, Speculative Session Forks, Budgets, and CoW Checkpoints — `poet-sandbox` provides millisecond warm-world branching and copy-on-write filesystem rewind across both its Rust libraries and CLI:
- `chrysopoet/sandbox/workspace-visibility-and-seeds` [design]: Workspace Visibility, Size Pre-Flight, Path-Dependency Grants, and Read-Only Build Seeds — `poet-sandbox` controls which project files enter a guest world image so builds stay fast, bounded, and isolated across runs:
- `chrysopoet/sandbox/zero-config-cli-and-agent-hooks` [interfaces]: Zero-Config CLI, Inline Grants, Compound Shell Hooks, and MCP Server — `poet-sandbox` provides zero-config developer ergonomics and coding-agent integration alongside its full scripted subcommands:

## Open Questions
- Q1, Q8, Q9, Q17, Q21, Q22, Q23


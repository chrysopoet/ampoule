# State: src

Stage: public.

## Architecture
- `chrysopoet/sandbox/belljar-runner-and-packs` [design]: Belljar Process-VM Runner, Consolidated Toolchain Packs, and Single-Clone Builds — `ampoule`'s VM sandbox runs exclusively on `belljar` (`ampoule-belljar`), with all microVM/`libkrun`/guest-agent/custom-guest-image code deleted and all dependencies pinned for ...
- `chrysopoet/sandbox/sandbox-architecture` [product]: Sandbox Architecture, Policy, Receipts, Channels, and Cross-Platform Contracts — `ampoule` confines untrusted commands and host-native engines behind one default-deny policy format, one signed receipt format, and a clean ports-and-adapters Rust workspace:
- `chrysopoet/sandbox/swarms-forks-and-checkpoints` [design]: Warm-World Swarms, Speculative Session Forks, Budgets, and CoW Checkpoints — `ampoule` provides millisecond warm-world branching and copy-on-write filesystem rewind across both its Rust libraries and CLI:
- `chrysopoet/sandbox/workspace-visibility-and-seeds` [design]: Workspace Visibility, Size Pre-Flight, Path-Dependency Grants, and Read-Only Build Seeds — `ampoule` controls which project files enter a guest world image so builds stay fast, bounded, and isolated across runs:
- `chrysopoet/sandbox/zero-config-cli-and-agent-hooks` [interfaces]: Zero-Config CLI, Inline Grants, Compound Shell Hooks, and MCP Server — `ampoule` provides zero-config developer ergonomics and coding-agent integration alongside its full scripted subcommands:

## Plan
- Ready: chrysopoet/sandbox/swarm-wave-pacing, chrysopoet/sandbox/cold-readahead

## Open Questions
- Q1, Q7, Q8, Q9, Q17, Q21, Q22, Q23, Q24

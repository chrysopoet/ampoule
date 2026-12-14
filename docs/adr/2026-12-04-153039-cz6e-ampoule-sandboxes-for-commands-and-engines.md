# ADR cz6e: ampoule: sandboxes for commands and engines

## Context

ampoule confines what a program may touch: its files, its network and its hardware. Two kinds of program need it. A command that an agent chose may be hostile, so it runs in a VM over a copy of the project. An inference engine parses model files and templates from outside and listens for requests, so it runs under the system's own sandbox. Starting and watching the processes is a separate need, met by sequester, which ampoule depends on and does not contain.

## Decision

**Stage:** incubating.

### What it is

- **ampoule runs a program in a sandbox that the policy describes.** Two sandboxes exist, and they share one policy file and one receipt:
  - the **VM sandbox** (`ampoule vm`): a command runs in a libkrun microVM with no network device. Its workspace is a layer over the project, its writes come back as a changeset, its network reaches only the hosts the policy names, and its secrets are placeholders replaced on the way out;
  - the **native sandbox** (`ampoule native`): a program runs under the system's own sandbox, with the App Sandbox on macOS and Landlock with seccomp on Linux. Its files are read in place, and it has no network out unless it listens.
- **Both are needed.** Commands are the core risk of an agent, so they get a full VM. Engines are not in a VM, because the GPU exists only on the host; an engine's native parsers are confined instead.
- **Default deny.** A policy names every folder, host, port, socket and secret a run may use. The default policy grants the workspace read-write and nothing else.
- **ampoule decides nothing about access beyond the policy it is given.** The policy is a TOML file, read from the workspace's ampoule folder by default.
- **Each sandbox writes a signed receipt.** It holds the policy as applied, every network decision, the changeset, and the start checks. It is signed with a per-user key through touchmark, and the key lives in the system's secret store.
  - **Its boundary log, the network decisions, is a touchmark chain:** one event for each decision, in order, each linked to the one before, sealed with the receipt's key under the receipt's own domain line. The receipt's content stays: each event holds the decision's fields as before.
  - **A receipt is checked log first:** the chain, then the signature, then that the seal and the signature are made with one key. So a changed, removed or added decision is refused at the index of the first that differs (`receipt_log_broken`), also when the receipt was signed again. A seal that does not verify or is another key's, a last link that is not the one sealed, and a log that is not a chain each have their own code.
- **Tier 0.** Depends on sequester, spile, potion, workroom and touchmark by path. It is public after them.

### Shared parts

- **One base image,** pinned in `image/lock` for each architecture, built reproducibly, and checked for its digest before any boot. Languages and tools come as **packs**: read-only disks or mounts from a catalog pinned by version and checksum.
- **Workspaces** are found and created through workroom. A run holds its workspace while it runs.
- **Network rules** are spile's: a host allow list, suffix patterns, tunnels for HTTPS, inspection of HTTPS only where a secret must reach the host, and refusal of private addresses.
- **The policy's network section is spile's, passed on unchanged.** Its two keys, `hosts` and `[[secrets]]`, have spile's format, parser and schema (`spile-toml`). `ampoule-policy` parses the file once, lets spile's parser take the two keys from it, and reads the rest itself; its schema's `hosts` and `secrets` are spile's. So there is one parser of the section and one matcher of hosts.
  - **The secrets' values stay with ampoule.** For each secret the section binds, ampoule asks its store, keeps its own refusals (`secret_missing`, a value that cannot be read or is empty), and gives the values to the section, which makes the rules.
  - **The section is checked before any value is asked for,** so the store is never asked about a name that is not valid, or about a secret bound to a host that is not allowed. With two faults in one file, a fault of ampoule's own keys' shape is reported first, then the section's, then the rest of ampoule's rules. A fault of the section's shape names its key, not its line.
- **Secrets** are never in the policy or the receipt. A secret is a placeholder in the guest, substituted only in the `Authorization` header to the hosts it is bound to.

### Interface

- `ampoule policy init`, `ampoule toolchain lock`, `ampoule secret set|delete`, `ampoule receipt verify|key`.
- `ampoule vm run`, `ampoule vm session`, `ampoule vm shell`: one command, a session of many commands in one VM, and an interactive shell.
- `ampoule kept`: the copies kept on disk, their changes, a git patch or a branch from them.
- `ampoule native run`: a program in the native sandbox.
- Every command has `--json`, and `ampoule schema` prints the schema of every output and input. Exit codes and errors follow the project's command-line rules.

The commands and their details are in the README of `ampoule-cli`.

### Crates

Each library crate is its own build unit, and its README says what it owns and what it depends on.

| Crate | Is | Depends on |
|---|---|---|
| `ampoule-sandbox` | The core: policy rules, grants, changeset rules, receipts, the ports `Workspace`, `Machine`, `Egress`, `Images`, `Confiner`, `Download` | `sequester`, `spile` |
| `ampoule-policy` | The policy file: parsing, its schema, defaults, the workspace's policy source | `ampoule-sandbox`, `potion`, `spile-toml` |
| `ampoule-vm` | The composition of the VM sandbox from the adapters | the adapters, `ampoule-data` |
| `ampoule-data` | Where things are kept: copies, images, runner, workspace folders | `workroom`, `workroom-fs` |
| `ampoule-cli` | The `ampoule` command, an adapter | the libraries |
| `ampoule-krun`, `ampoule-clone`, `ampoule-relay`, `ampoule-image`, `ampoule-toolchain`, `ampoule-download`, `ampoule-receipt`, `ampoule-secrets`, `ampoule-keychain`, `ampoule-channel`, `ampoule-install`, `ampoule-appsandbox`, `ampoule-landlock`, `ampoule-agent`, `ampoule-wire` | Adapters and guest pieces, each named by its technology | the core and the ports |
| `ampoule-testkit`, `ampoule-consumer` | Fakes and contracts; tests that use only the libraries | |

No crate other than the platform adapters holds `unsafe`. The platform adapters are `ampoule-clone`, `ampoule-krun`, `ampoule-appsandbox`, `ampoule-landlock` and `ampoule-agent`, and each keeps its `unsafe` in one module with a comment on every block.

### Criteria

Set before the work.

- **Behaviour:** every port has a contract that its fake and its adapter pass. Each start check, each refusal and each cleanup has a test.
- **Speed, on the developer's Mac:** a VM boot to the agent's answer has a median below 250 ms, a relay request adds little to a process start, and a further command in a session costs little beside a new run. The bounds on the relay and the clone are in [ADR p34v](2026-12-05-114052-p34v-how-the-sandbox-is-tested.md).
- **Security:** a secret's value is in no VM memory or disk in 100 runs, and a request to a host the policy does not allow never reaches it.
- **Compatibility:** macOS is verified. Linux and Windows are built and linted, and their behaviour is not verified.

### Supported systems and tests

- **macOS** is the verified system: the VM sandbox on libkrun and the native sandbox on the App Sandbox.
- **Linux:** the native sandbox on Landlock is tested in the container of the cross-system check, and the VM sandbox needs KVM, which that container does not give, so it is built, not verified.
- **Windows:** the VM sandbox is refused with `sandbox_unsupported`, because libkrun has no released Windows backend. Commands are never run unconfined there.
- **Architecture:** x86-64 has no pinned base image, so the default policy is refused there.
- Tests that need the machine's hypervisor or the App Sandbox are opt-in, in the local 5-minute and 30-minute groups.

### Pinned forks

libkrun is pinned to a build with eight patches of ampoule's own, for read-only shares, memory charging and the Windows path. Each patch has its name in `libkrun/` and a reason in the crate README of `ampoule-krun`.

## Consequences

**Positive**
- One policy, one receipt and one set of refusals for two kinds of sandbox.
- A command that loses its way cannot reach the network or the host's files it was not given.
- Supervision is one product, used by every product that starts programs.

**Negative**
- It depends on a pinned fork of libkrun, which must be kept current with each libkrun release.
- Verified on one system. Linux and Windows are not verified for behaviour, so a claim about them is not made.
- Every product that uses ampoule depends on five products first, which must be public before it.

## Alternatives considered

- **Engines in a microVM.** The GPU is not reachable from a guest on macOS, so every GPU path would still need a host process. Rejected: the engine's native piece is confined instead.
- **One sandbox for both kinds.** A command needs a VM, and an engine needs the GPU and files in place. Rejected for the two forms above.
- **Copies of the project per run.** Their cost grows with the workspace. Rejected for a layer over the workspace, whose start does not grow.
- **ampoule's own parser and schema of the network section,** over spile's matcher. Two readers of one format drift apart: ampoule's schema took host names of 254 and 255 characters that the parser refused, and the store was asked for a secret's value before its name was checked. Rejected for spile's parser.
- **The boundary log as a plain list,** covered only by the receipt's signature. A changed decision then fails the signature alone, which cannot say which decision changed. Rejected for the chain.
- **Secrets as environment variables.** They appear in the process list and in shell history. Rejected for the store and placeholders.
- **Debian as the base image.** Much larger than Wolfi's, and a second package installer. Rejected.
- **Ollama as an engine.** Its inference is llama.cpp's, and the runtime list of the chrysopoet principles does not name it. Rejected.

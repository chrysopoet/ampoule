---
number: 0022
title: "The VM sandbox and the native sandbox: two named ways to confine a program, and the GPU as a grant"
type: decision
status: Approved
date: 2026-12-05
amends: [0005, 0009, 0017, 0018]
needs: [0004, 0005, 0009, 0017, 0018]
---
# ADR 0022: The VM sandbox and the native sandbox: two named ways to confine a program, and the GPU as a grant

Approved by the owner on 2026-12-05, who chose the names `vm` and `native`, and the GPU as a grant that is off by default.

## Context

ampoule has two ways to confine a program: a microVM over a copy of the project ([ADR 0005](0005-the-command-sandbox.md), command `sandbox run`), and the system's own sandbox, the App Sandbox on macOS and Landlock on Linux ([ADR 0017](0017-the-engine-sandbox-on-macos.md), [ADR 0018](0018-the-engine-sandbox-on-linux.md), command `engine run`).

The second is named after the first thing it was used for. That is one user's detail: a user may confine a compiler that needs the GPU, an image tool, or a program that exists only for the host. The product owns its types and does not take their shape from one use. What the user chooses between is the kind of confinement:

| | VM sandbox | Native sandbox |
|---|---|---|
| GPU | no | yes |
| Programs | Linux programs from the image | the host's own programs |
| Isolation | a separate kernel | the host's kernel, restricted |
| Writes | to a copy; the changes come back to apply or discard | to a folder of its own; no changes reported |
| Network | a relay: named hosts only, secrets as placeholders | none out; listening only when granted |
| Start | about 150 ms | none worth measuring |

The reason for the native sandbox is the GPU, which does not reach a microVM ([ADR 0004](0004-the-sandbox-mechanism.md)). Granting it is a choice of how much of the machine a program can touch: a GPU driver is a large surface that parses what a program sends it.

Checked on 2026-12-05 on this Mac: a program under an App Sandbox helper signed with `app-sandbox` alone opens a Metal device (`MTLCreateSystemDefaultDevice` returns the Apple M5 Pro), as the same program does on the host. No entitlement that withholds Metal is known, and none was found. On Linux the devices are granted by path, so they can be withheld.

## Decision

### Names

- **The VM sandbox** is `ampoule vm run` (today `sandbox run`). Its sandbox session form, when built ([ADR 0021](0021-what-ampoule-needs-next.md)), is `ampoule vm sandbox session`.
- **The native sandbox** is `ampoule native run` (today `engine run`).
- **Neither is "the sandbox".** `ampoule run`, the supervisor alone, is unchanged. The product's name stays for what it is: a sealed vessel with two kinds.
- **The words are fixed in the glossary** before code uses them: *VM sandbox* and *native sandbox*.
- **The help says the trade-off.** The root start-here text and each command's help say in a line what the user gets and gives up:
  - `vm run`: a Linux microVM over a copy of the project: the strongest isolation, the changes as a diff, the network only to named hosts; no GPU.
  - `native run`: the system's own sandbox: the machine's own programs and the GPU, files read in place, no network out.

### The native sandbox is not about engines

- **`native run`** takes `--folder DIR` (the program's folder: its programs and libraries; today `--engine`), `--file NAME=PATH` and `--read-only DIR` as before, `--listen` (today `--serves`), and `--gpu`. The program is a path inside the folder.
- **The library types** lose the use: `EngineRequest` becomes `NativeRequest`, `EngineFile` becomes `NativeFile`, its `engine` field `folder`, its `serves` field `listen`; it gains `gpu`. The `Confiner` port keeps its name, which describes its behaviour. `EngineRequest::validate` and `FILES_PLACEHOLDER` follow. The testkit's `engine` module and `engine_contract!` become `native` and `native_contract!`.
- **The JSON output** `engine_run` becomes `native_run`; `sandbox_run` becomes `vm_run`; the schema's inputs are renamed to match.
- **The adapter crates** keep the names of their technologies: `ampoule-appsandbox`, `ampoule-landlock`, and for Windows, when its ADR is written, the one for AppContainer. An adapter is named after what it uses.
- **Backwards compatibility is not kept** (chrysopoet principles 0006): the old command names and type names are removed, not kept beside the new ones. The change is named as breaking in its commit.

### The GPU is a grant

- **`--gpu` is off by default** (`gpu: false`). It is the one way to say a program may use the GPU.
- **On Linux it is enforced.** Without it the helper grants none of the GPU's devices (`/dev/dri`, `/dev/kfd`, `/dev/nvidia*`); with it, those that exist. The refusal is tested with a probe, as the other denials are.
- **On macOS it cannot be withheld.** The App Sandbox gives a confined program Metal whatever it is signed with. This is a difference that comes from the platform, and it is documented, not hidden:
  - `--gpu` is accepted, and its use is recorded.
  - A run without `--gpu` still works. Its report says so plainly: the program could use the GPU, because macOS's App Sandbox cannot withhold it. The `native_run` output carries `"gpu": {"granted": false, "enforced": false}`.
  - A run is not refused for lacking `--gpu` on macOS: that would fail the default command there and gain nothing.
- **On Windows,** when its ADR is written, AppContainer capabilities decide whether the GPU can be withheld; the same two fields say what happened.
- **The report and the output** give `gpu.granted` (what the caller asked for) and `gpu.enforced` (whether the system could hold the program to it), so a caller sees the difference between a grant and a guarantee.

### What this ADR changes, and what it does not

- **It changes names and one flag.** The mechanisms, the rules of a request, the error codes, the helpers and the tests' cases are as ADRs 0017 and 0018 say.
- **The ADRs it amends** are not edited: this one says what replaces their names, and the code and READMEs follow it. Each of them keeps its reasons.
- **It is built in one change,** with the glossary entries, the renamed types and commands, the schema and its snapshot, the READMEs, the tests (the Linux probe for `--gpu`, the macOS report), and the architecture and documentation tests' lists.

### Criteria

- No file of the product mentions `engine run`, `sandbox run`, `EngineRequest`, `engine_run` or `sandbox_run` except these ADRs and the history they describe.
- On Linux, a program run without `--gpu` cannot open a GPU device that exists on the machine, and with it can; where the container has none, the test checks the grants the helper is given.
- On macOS, `native run` without `--gpu` reports `enforced: false`, and the schema describes both fields; a test checks the JSON against the schema.
- The root help names both kinds with their trade-off, and the test that every command in it parses still passes.

## Consequences

**Positive**
- A user chooses by what they get: the GPU or the VM's isolation, the host's programs or Linux's.
- The library and the command carry no trace of one user's use, so another product can confine anything.
- The GPU is a grant where the system can enforce it, and where it cannot, the output says so.

**Negative**
- A breaking change to commands, types, schema names and a snapshot, in a product with consumers inside the project.
- On macOS `--gpu` records an intent that is not enforced. The output says so, but a user may expect a guarantee.
- Two nouns to learn, where one verb and a flag might have done.

## Alternatives considered

- **`isolated` and `native`.** Both are isolated; the first suggests the other is not. Rejected.
- **`vm` and `os`,** **`vm` and `host`,** **`guest` and `host`.** `os` says little, and `host` clashes with the hosts a policy allows and with the folders a grant names. Rejected.
- **`vm` and `gpu`.** It names the reason, not the kind: a user may choose the native sandbox for the host's programs. Rejected.
- **`strict` and `light`.** It suggests one is the weaker version of the other and says nothing of the GPU or the programs. Rejected.
- **One command with `--mode`.** [ADR 0005](0005-the-command-sandbox.md) rejected two shapes under one command: the two have different inputs (a workspace and a policy file, a folder and files) and different outputs (a changeset and a receipt, an exit and a memory figure).
- **The GPU always on in the native sandbox.** It leaves a program that needs none with the exposure, against least access. Rejected.
- **Refusing a native run without `--gpu` on macOS,** since it cannot be enforced there. It would fail the default command on one system for no gain. Rejected.

## Open questions

- **Receipts for the native sandbox.** A native run reports an exit and a memory figure, and no receipt. Whether it gets one, signed as [ADR 0019](0019-signed-receipts.md) says, with the grants and the GPU in it, is for when a caller needs it.
- **A way to withhold the GPU on macOS,** if Apple adds one; then `enforced` becomes true there.

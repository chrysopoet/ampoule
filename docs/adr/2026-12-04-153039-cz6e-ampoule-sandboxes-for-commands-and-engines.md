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
- **Tier 0.** Depends on sequester, spile, potion, workroom, touchmark and carboy by path. It is public after them.

### Shared parts

- **One base image,** pinned in `image/lock` for each architecture by its digest, built reproducibly, and checked for its digest before any boot. Languages and tools come as **packs** (below).
  - **The digest is carboy's root digest of the image folder,** worked out without writing an image. The build pins it with a digest program over carboy, and a run checks it, so the two cannot disagree. A pipe or a socket is counted as a node of its kind, as carboy's image holds one; a device in the folder is refused, since an image holds none.
  - **A stamp keeps a run from hashing the image each time:** beside the folder, it holds the digest and a fingerprint of the folder's metadata, and is believed while the fingerprint holds. A stamp of an earlier form of the digest is not believed.
  - **`ampoule-image` fetches the image when the machine has none:** its archive checked against its SHA-256, unpacked as a root with its modes less set-id bits (a folder keeps its sticky bit, as `/tmp` has it), and its tree checked against its digest.
- **Workspaces** are found and created through workroom. A run holds its workspace while it runs.
- **Each command of a session is a turn, and a turn sees the host's edits** to the folders the world reads, as the tier can give it. What the world wrote stays its own: a host's edit to such a path is reported when the changeset is applied (`workspace_changed`), never merged. A kept copy is written only by its guest during a session and by its caller between sessions, and has no forks. A swarm's clones go on from a running world of a session, not from a kept copy, and write nothing to the copy ([ADR nm3g](2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)).
  - **The belljar tier** refreshes its image with carboy before each command, so a command sees its root and grants as the host has them when it starts, and nothing changes under it while it runs ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)).
  - **The microVM** reads its workspace and shares through its file server, which may show a host's edit only once the guest's cache of it expires, not at the turn; its disks stay as the session started, since the machine attaches a disk only at boot.
- **Network rules** are spile's: a host allow list, suffix patterns, tunnels for HTTPS, inspection of HTTPS only where a secret must reach the host, and refusal of private addresses.
- **The policy's network section is spile's, passed on unchanged.** Its two keys, `hosts` and `[[secrets]]`, have spile's format, parser and schema (`spile-toml`). `ampoule-policy` parses the file once, lets spile's parser take the two keys from it, and reads the rest itself; its schema's `hosts` and `secrets` are spile's. So there is one parser of the section and one matcher of hosts.
  - **The secrets' values stay with ampoule.** For each secret the section binds, ampoule asks its store, keeps its own refusals (`secret_missing`, a value that cannot be read or is empty), and gives the values to the section, which makes the rules.
  - **The section is checked before any value is asked for,** so the store is never asked about a name that is not valid, or about a secret bound to a host that is not allowed. With two faults in one file, a fault of ampoule's own keys' shape is reported first, then the section's, then the rest of ampoule's rules. A fault of the section's shape names its key, not its line.
- **Secrets** are never in the policy or the receipt. A secret is a placeholder in the guest, substituted only in the `Authorization` header to the hosts it is bound to.

### Toolchain packs

- **A pack is potion's.** A policy names it as `KIND@VERSION`: `rust`, `node`, `go` or `python` at an exact version, or the `userland` (the C compiler and linker, Wolfi's packages) at the dated version potion pins. ampoule keeps no catalog of packs: potion's installer for the kind builds the pack in ampoule's install world ([ADR 34ff](2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)), which reaches only the installer's hosts.
- **The lock beside the policy pins each pack by potion's digest,** in potion's lock format. A pack the lock does not name is built the first time a run or `ampoule toolchain lock` needs it, and locked with the digest it came out with. A locked pack that builds with another digest is refused, and nothing of it is kept.
- **A pack is kept as a read-only disk image,** `~/.chrysopoet/ampoule/toolchains/<potion digest>/pack.img`, written from the tree potion's store gives back, checked against its digest, with the image's SHA-256 stamped beside it. potion's store is used only while a pack is made, in a work folder in the system's temporary folder, since the install world makes that folder a workspace. A run checks each image against its stamp while the guest boots, mounts it at `/toolchains/<kind>`, and puts the pack's bin folders on `PATH`. The receipt names each pack's digest and its image's.
- **The userland gets ampoule's scripts** for its compiler (`cc`, `c++`, `ar` and the like), which give it the pack's sysroot and libraries where it is mounted. A Rust project's first policy names it, since Rust links with `cc` on Linux.
- **On macOS a pack whose names differ only in case** (the userland's Linux headers, Python's terminfo) is made on a sparse case-sensitive APFS disk image that ampoule makes once in its packs' folder and attaches while the pack is made.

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
| `ampoule-sandbox` | The core: policy rules, grants, changeset rules, receipts, the ports `Workspace`, `Machine`, `Egress`, `Images`, `Confiner`, `DiskWriter` | `sequester`, `spile` |
| `ampoule-policy` | The policy file: parsing, its schema, defaults, the workspace's policy source | `ampoule-sandbox`, `ampoule-potion`, `potion`, `spile-toml` |
| `ampoule-potion` | Toolchain packs from potion: references, the lock, the packs kept as disk images | `ampoule-sandbox`, potion's crates |
| `ampoule-vm` | The composition of the VM sandbox from the adapters | the adapters, `ampoule-data` |
| `ampoule-data` | Where things are kept: copies, images, runner, workspace folders | `workroom`, `workroom-fs` |
| `ampoule-cli` | The `ampoule` command, an adapter | the libraries |
| `ampoule-krun`, `ampoule-clone`, `ampoule-relay`, `ampoule-image`, `ampoule-download`, `ampoule-receipt`, `ampoule-secrets`, `ampoule-keychain`, `ampoule-channel`, `ampoule-install`, `ampoule-appsandbox`, `ampoule-landlock`, `ampoule-agent`, `ampoule-wire` | Adapters and guest pieces, each named by its technology | the core and the ports |
| `ampoule-testkit`, `ampoule-consumer` | Fakes and contracts; tests that use only the libraries | |

No crate other than the platform adapters holds `unsafe`. The platform adapters are `ampoule-clone`, `ampoule-krun`, `ampoule-belljar`, `ampoule-appsandbox`, `ampoule-landlock` and `ampoule-agent`, and each keeps its `unsafe` in one module with a comment on every block.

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
- A pack's first use builds it in a VM, which takes longer than a download of reviewed archives did (ledgerbook measurement `ampoule-catalog-vs-potion`, 2026-12-14), and needs the network and the installer's hosts. A kept pack costs the same check of its image as before.
- The command ships potion's installers and its store, and carboy under the store, in place of the catalog's unpacker; with them a second version of `sha2`, carboy's, until the two products take one.
- Verified on one system. Linux and Windows are not verified for behaviour, so a claim about them is not made.
- Every product that uses ampoule depends on six products first, which must be public before it.
- carboy's full digest of the guest image takes longer than ampoule's own tree digest did, within the bound of claim c20. A run pays it only when the image's stamp does not hold; the stamped check costs what it did (claim c19).

## Alternatives considered

- **Engines in a microVM.** The GPU is not reachable from a guest on macOS, so every GPU path would still need a host process. Rejected: the engine's native piece is confined instead.
- **One sandbox for both kinds.** A command needs a VM, and an engine needs the GPU and files in place. Rejected for the two forms above.
- **Copies of the project per run.** Their cost grows with the workspace. Rejected for a layer over the workspace, whose start does not grow.
- **No sync,** the rule before the turn: a session's commands read the project as it was when its copy was made, and nothing took in a host's edit during a session. It served one guest on a project nobody edited meanwhile, and an agent's next command did not see the user's edits. Rejected for the refresh at each turn, which the project chose; the world's writes are still its own, so a turn refreshes what it reads, not what it wrote.
- **ampoule's own parser and schema of the network section,** over spile's matcher. Two readers of one format drift apart: ampoule's schema took host names of 254 and 255 characters that the parser refused, and the store was asked for a secret's value before its name was checked. Rejected for spile's parser.
- **The boundary log as a plain list,** covered only by the receipt's signature. A changed decision then fails the signature alone, which cannot say which decision changed. Rejected for the chain.
- **A catalog of packs in ampoule:** each pack's downloads, URLs and SHA-256 reviewed and shipped with the build, unpacked by ampoule, with a resolver that wrote a lock for a version the catalog lacked. Faster at a pack's first use, since it downloads and builds nothing in a VM. Rejected: it was a second way to get a toolchain beside potion's installers, a list kept current by hand, and an unpacker of vendors' archives that ampoule had to keep safe; potion now serves every project file the catalog served.
- **Packs kept in potion's store, their tree written and imaged at every run.** potion's store keeps a pack as a carboy image, which the guest does not mount. Writing the tree and the disk at every run cost seconds where the check of a stamped image costs a fraction of one (same measurement). Rejected for the image kept beside its stamp.
- **ampoule's own tree digest** (`ampoule-tree-digest-1`): one record for each entry, hashed by ampoule's own threads, with a parallel walk of ampoule's own for the stamp's fingerprint. A second format of a folder's digest beside carboy's, kept by ampoule. Rejected for carboy's root digest; the change of form re-pinned the digest only, as the build of the same image bytes and archive shows. It also showed that the fetch dropped the sticky bit of `/tmp`, which the digest counts, so a fetched image failed its own check.
- **carboy's line for the guest image,** which keeps an image of the folder current by walk. It writes a copy of the guest's tree beside it, where the stamp costs a fingerprint of a few hundred entries (measurement `ampoule-image-check`). Not taken.
- **Secrets as environment variables.** They appear in the process list and in shell history. Rejected for the store and placeholders.
- **Debian as the base image.** Much larger than Wolfi's, and a second package installer. Rejected.
- **Ollama as an engine.** Its inference is llama.cpp's, and the runtime list of the chrysopoet principles does not name it. Rejected.

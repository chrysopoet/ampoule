+++
id = "chrysopoet/ampoule/cz6e"
area = "product"

[[claim]]
id = "c1"
text = "The policy's network section is the one spile's parser reads, and is refused with the identity spile gives"
check = "test crates/ampoule-policy/tests/policy.rs::the_network_section_is_the_one_spile_reads_and_refuses"

[[claim]]
id = "c2"
text = "The secret store is never asked about a secret the network section refuses"
check = "test crates/ampoule-policy/tests/policy.rs::the_store_is_never_asked_about_a_secret_the_section_refuses"

[[claim]]
id = "c3"
text = "A host name longer than 253 characters is refused by the schema and the parser alike"
check = "test crates/ampoule-policy/tests/policy.rs::a_host_name_longer_than_253_characters_is_refused_by_the_schema_and_the_parser"

[[claim]]
id = "c4"
text = "A changed decision fails the receipt's check at its index"
check = "test crates/ampoule-receipt/tests/receipt.rs::a_changed_decision_fails_the_receipts_check_at_its_index"

[[claim]]
id = "c5"
text = "The boundary log holds each decision in order, sealed with the receipt's key"
check = "test crates/ampoule-receipt/tests/receipt.rs::the_boundary_log_holds_each_decision_in_order_sealed_with_the_receipts_key"

[[claim]]
id = "c6"
text = "A log sealed with another key, or not a chain, has its own code"
check = "test crates/ampoule-receipt/tests/receipt.rs::a_log_sealed_with_another_key_or_not_a_chain_has_its_own_code"

[[claim]]
id = "c7"
text = "No toolchain catalog is left: no ampoule-toolchain crate, no toolchains/catalog, and no manifest names the crate"
check = "test crates/ampoule-cli/tests/architecture.rs::no_toolchain_catalog_is_left"

[[claim]]
id = "c8"
text = "potion serves every project file the toolchain catalog served, at the catalog's versions"
check = "test crates/ampoule-policy/tests/served.rs::potion_serves_every_project_file_the_catalog_served"

[[claim]]
id = "c9"
text = "The userland's compiler is the gcc the catalog served"
check = "test crates/ampoule-policy/tests/served.rs::the_userland_holds_the_catalogs_gcc"

[[claim]]
id = "c10"
text = "An unlocked pack is built once, kept as a disk image with its stamp, and locked by potion's digest"
check = "test crates/ampoule-packs/tests/packs.rs::an_unlocked_pack_is_installed_kept_as_an_image_and_locked"

[[claim]]
id = "c11"
text = "A locked pack that builds with another digest is refused and nothing of it is kept"
check = "test crates/ampoule-packs/tests/packs.rs::a_locked_pack_that_installs_with_another_digest_is_a_mismatch_and_nothing_is_kept"

[[claim]]
id = "c12"
text = "A pack is installed in a work folder outside the packs' folder, which the install world can make a workspace"
check = "test crates/ampoule-packs/tests/packs.rs::a_pack_is_installed_outside_the_folder_of_the_packs"

[[claim]]
id = "c13"
text = "An image changed on this machine fails its check"
check = "test crates/ampoule-packs/tests/packs.rs::a_changed_image_fails_its_check_and_is_left_to_look_at"

[[claim]]
id = "c14"
text = "Node, Go and Rust packs built by potion run in a guest, and are locked beside the policy"
check = "test crates/ampoule-cli/tests/cli.rs::the_toolchain_packs_run_in_a_guest"

[[claim]]
id = "c15"
text = "The userland's compiler builds C, C++, Rust with C and cgo in a guest"
check = "test crates/ampoule-cli/tests/cli.rs::the_c_compiler_pack_builds_c_rust_with_c_and_cgo"

[[claim]]
id = "c18"
text = "ampoule keeps no walk and no tree digest of its own"
check = "test crates/ampoule-cli/tests/architecture.rs::no_walk_or_tree_digest_of_ampoules_own_is_left"

[[claim]]
id = "c19"
text = "Programs of many profiles started and stopped together each get their own empty container, and every profile shares the pool's containers"
check = "test crates/ampoule-appsandbox/tests/confinement.rs::many_programs_of_many_profiles_start_and_stop_together_and_share_the_pools_containers"
+++
# ampoule: sandboxes for commands and engines

## Context

ampoule confines what a program may touch: its files, its network and its hardware. Two kinds of program need it. A command that an agent chose may be hostile, so it runs in a VM over a copy of the project. An inference engine parses model files and templates from outside and listens for requests, so it runs under the system's own sandbox. Starting and watching the processes is a separate need, met by sequester, which ampoule depends on and does not contain.

## Current State

**Stage:** incubating.

### What it is

- **ampoule runs a program in a sandbox that the policy describes.** Two sandboxes exist, and they share one policy file and one receipt:
  - the **VM sandbox** (`ampoule vm`): a command runs in a belljar world, a process VM with no guest kernel, rooted in potion's userland pack ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)), whose only way out is the host's relay. Its workspace is a layer over the project, its writes come back as a changeset, its network reaches only the hosts the policy names, and its secrets are placeholders replaced on the way out;
  - the **native sandbox** (`ampoule native`): a program runs under the system's own sandbox, with the App Sandbox on macOS and Landlock with seccomp on Linux. Its files are read in place, and it has no network out unless it listens.
- **Both are needed.** Commands are the core risk of an agent, so they get a full VM. Engines are not in a VM, because the GPU exists only on the host; an engine's native parsers are confined instead.
- **Default deny.** A policy names every folder, host, port, socket and secret a run may use. The default policy grants the workspace read-write and nothing else.
- **ampoule decides nothing about access beyond the policy it is given.** The policy is a TOML file, read from the workspace's ampoule folder by default.
- **Each sandbox writes a signed receipt.** It holds the policy as applied, every network decision, the changeset, and the start checks. It is signed with a per-user key through touchmark, and the key lives in the system's secret store.
  - **Its boundary log, the network decisions, is a touchmark chain:** one event for each decision, in order, each linked to the one before, sealed with the receipt's key under the receipt's own domain line. The receipt's content stays: each event holds the decision's fields as before.
  - **A receipt is checked log first:** the chain, then the signature, then that the seal and the signature are made with one key. So a changed, removed or added decision is refused at the index of the first that differs (`receipt_log_broken`), also when the receipt was signed again. A seal that does not verify or is another key's, a last link that is not the one sealed, and a log that is not a chain each have their own code.
- **Tier 0.** Depends on sequester, spile, potion, workroom, touchmark, carboy and belljar by path. It is public after them.

### Shared parts

- **No base image of ampoule's own.** A world's root is potion's userland pack, a pack as any other (below), read in place, and locked in ampoule's own `root.lock` in the packs' folder ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). Languages and tools come as **packs** too.
- **Workspaces** are found and created through workroom. A run holds its workspace while it runs.
- **Each command of a session is a turn, and a turn sees the host's edits** to the folders the world reads. What the world wrote stays its own: a host's edit to such a path is reported when the changeset is applied (`workspace_changed`), never merged. A kept copy is written only by its guest during a session and by its caller between sessions, and has no forks. A swarm's clones go on from a running world of a session, not from a kept copy, and write nothing to the copy ([ADR nm3g](2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)).
  - **The runner refreshes its world's image with carboy before each command,** so a command sees its root and grants as the host has them when it starts, and nothing changes under it while it runs ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)).
- **Network rules** are spile's: a host allow list, suffix patterns, tunnels for HTTPS, inspection of HTTPS only where a secret must reach the host, and refusal of private addresses.
- **The policy's network section is spile's, passed on unchanged.** Its two keys, `hosts` and `[[secrets]]`, have spile's format, parser and schema (`spile-toml`). `ampoule-policy` parses the file once, lets spile's parser take the two keys from it, and reads the rest itself; its schema's `hosts` and `secrets` are spile's. So there is one parser of the section and one matcher of hosts.
  - **The secrets' values stay with ampoule.** For each secret the section binds, ampoule asks its store, keeps its own refusals (`secret_missing`, a value that cannot be read or is empty), and gives the values to the section, which makes the rules.
  - **The section is checked before any value is asked for,** so the store is never asked about a name that is not valid, or about a secret bound to a host that is not allowed. With two faults in one file, a fault of ampoule's own keys' shape is reported first, then the section's, then the rest of ampoule's rules. A fault of the section's shape names its key, not its line.
- **Secrets.** The policy names a binding. The guest gets a placeholder and the host relay substitutes the value in the outbound `Authorization` header only for the bound hosts. Ampoule omits the stored value from the policy and receipt fields it constructs. Bind only hosts trusted to keep that value confidential. A host can return it in a response that the guest can read, save or print. Response bytes pass through without a secret filter. A literal filter could miss encoded or fragmented copies, so do not grant the binding if the destination cannot be trusted.

### Toolchain packs

- **A pack is potion's.** A policy names it as `KIND@VERSION`: `rust`, `node`, `go` or `python` at an exact version, or the `userland` (the C compiler and linker, Wolfi's packages) at the dated version potion pins. ampoule keeps no catalog of packs: potion's installer for the kind builds the pack in ampoule's install world ([ADR 34ff](2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md)), which reaches only the installer's hosts.
- **The lock beside the policy pins each pack by potion’s digest.** For a missing pin, check one unambiguous local disk with matching kind, version, architecture and producer. Verify its image and sidecar before pinning it. New installations retain a single-row `pack.lock` beside the disk. Existing pins remain authoritative, including for older disks without that record. When no unique match exists, installation needs a world. Reject a rebuild whose digest differs from its pin.
- **A pack is kept as a read-only disk image,** `~/.chrysopoet/ampoule/toolchains/<potion digest>/pack.img`, written from the tree potion's store gives back, checked against its digest, with the image's SHA-256 stamped beside it. potion's store is used only while a pack is made, in a work folder in the system's temporary folder, since the install world makes that folder a workspace. A run checks each image against its stamp while the world boots, places it at `/toolchains/<kind>` as a shared image, and puts the pack's bin folders on `PATH`. The receipt names each pack's digest and its image's.
- **The userland gets ampoule's scripts** for its compiler (`cc`, `c++`, `ar` and the like), which give it the pack's sysroot and libraries where it is mounted. A Rust project's first policy names it, since Rust links with `cc` on Linux.
- **On macOS a pack whose names differ only in case** (the userland's Linux headers, Python's terminfo) is made on a sparse case-sensitive APFS disk image that ampoule makes once in its packs' folder and attaches while the pack is made.

### Interface

- `ampoule policy init`, `ampoule toolchain lock`, `ampoule secret set|delete`, `ampoule receipt verify|key`.
- `ampoule vm run`, `ampoule vm session`, `ampoule vm shell`: one command, a session of many commands in one VM, and an interactive shell.
- `ampoule kept`: the copies kept on disk, their changes, a git patch or a branch from them.
  - **A commit inside a copy.** Review changes under `.git` as files. To bring back the work, export a patch or branch. Both take the current project files against the original base and exclude the copy’s top-level `.git`. The branch has one new commit on that base, including edits made since the command committed. The source keeps its checked-out branch, index and working files. The copy keeps its own history. File-level apply remains separate from branch export.
- `ampoule native run`: a program in the native sandbox.
- Every command has `--json`, and `ampoule schema` prints the schema of every output and input. Exit codes and errors follow the project's command-line rules.

The commands and their details are in the README of `ampoule-cli`.

### Crates

Each library crate is its own build unit, and its README says what it owns and what it depends on.

| Crate | Is | Depends on |
|---|---|---|
| `ampoule-sandbox` | The core: policy rules, grants, changeset rules, receipts, the ports `Workspace`, `Machine`, `Egress`, `Confiner`, `DiskWriter` | `sequester`, `spile` |
| `ampoule-policy` | The policy file: parsing, its schema, defaults, the workspace's policy source | `ampoule-sandbox`, `ampoule-potion`, `potion`, `spile-toml` |
| `ampoule-potion` | Toolchain packs from potion: references, the lock, the packs kept as disk images | `ampoule-sandbox`, potion's crates |
| `ampoule-vm` | The composition of the VM sandbox from the adapters | the adapters, `ampoule-data` |
| `ampoule-data` | Where things are kept: copies, packs, runner, workspace folders | `workroom`, `workroom-fs` |
| `ampoule-cli` | The `ampoule` command, an adapter | the libraries |
| `ampoule-belljar`, `ampoule-clone`, `ampoule-upper`, `ampoule-carboy`, `ampoule-relay`, `ampoule-download`, `ampoule-receipt`, `ampoule-secrets`, `ampoule-keychain`, `ampoule-channel`, `ampoule-install`, `ampoule-appsandbox`, `ampoule-landlock`, `ampoule-wire` | Adapters and guest pieces, each named by its technology | the core and the ports |
| `ampoule-testkit`, `ampoule-consumer` | Fakes and contracts; tests that use only the libraries | |

No crate other than the platform adapters holds `unsafe`. The platform adapters are `ampoule-clone`, `ampoule-upper`, `ampoule-keychain`, `ampoule-belljar`, `ampoule-appsandbox` and `ampoule-landlock`, and each keeps its `unsafe` in one module with a comment on every block.

### Criteria

Set before the work.

- **Behaviour:** every port has a contract that its fake and its adapter pass. Each start check, each refusal and each cleanup has a test.
- **Speed, on the developer's Mac:** a world's start to its start checks' answer has a median below 250 ms, a relay request adds little to a process start, and a further command in a session costs little beside a new run. The bounds on the relay and the clone are in [ADR p34v](2026-12-05-114052-p34v-how-the-sandbox-is-tested.md).
- **Security.** Verify that a request to a disallowed host never reaches it. For a bound host, verify substitution at the receiver. Across 100 fixed responses, check the paused snapshot and read-only image for the literal synthetic value. The reflecting control must detect that value in the snapshot. The stronger claim that no secret ever enters guest memory fails this control. A scan at one pause cannot rule out transient, transformed or fragmented copies. See the [guest checks](../../crates/ampoule-vm/measurements/worlds/criteria.md).
- **Compatibility:** macOS is verified. Linux and Windows are built and linted, and their behaviour is not verified.

### Supported systems and tests

- **macOS on Apple silicon** is the verified system: the VM sandbox on belljar's Hypervisor.framework platform and the native sandbox on the App Sandbox.
- **Linux:** the native sandbox on Landlock is tested in the container of the cross-system check. The VM sandbox is refused with `sandbox_unsupported` until belljar has a KVM platform, one adapter more.
- **Windows:** the VM sandbox is refused with `sandbox_unsupported` until belljar has a Windows platform. Commands are never run unconfined there.
- Tests that need the machine's hypervisor or the App Sandbox are opt-in, in the local 5-minute and 30-minute groups.

## Consequences

**Positive**
- One policy, one receipt and one set of refusals for two kinds of sandbox.
- A command that loses its way cannot reach the network or the host's files it was not given.
- Supervision is one product, used by every product that starts programs.

**Negative**
- The VM sandbox runs only where belljar has a platform: macOS on Apple silicon for now.
- A pack's first use builds it in a VM, which takes longer than a download of reviewed archives did (ledgerbook measurement `ampoule-catalog-vs-potion`, 2026-12-14), and needs the network and the installer's hosts. A kept pack costs the same check of its image as before.
- The command ships potion's installers and its store, and carboy under the store, in place of the catalog's unpacker; with them a second version of `sha2`, carboy's, until the two products take one.
- Verified on one system. Linux and Windows are not verified for behaviour, so a claim about them is not made.
- Every product that uses ampoule depends on seven products first, belljar among them, which must be public before it.

## Alternatives considered

- **Engines in a VM.** The GPU is not reachable from a guest on macOS, so every GPU path would still need a host process. Rejected: the engine's native piece is confined instead.
- **One sandbox for both kinds.** A command needs a VM, and an engine needs the GPU and files in place. Rejected for the two forms above.
- **Copies of the project per run.** Their cost grows with the workspace. Rejected for a layer over the workspace, whose start does not grow.
- **No sync,** the rule before the turn: a session's commands read the project as it was when its copy was made, and nothing took in a host's edit during a session. It served one guest on a project nobody edited meanwhile, and an agent's next command did not see the user's edits. Rejected for the refresh at each turn, which the project chose; the world's writes are still its own, so a turn refreshes what it reads, not what it wrote.
- **ampoule's own parser and schema of the network section,** over spile's matcher. Two readers of one format drift apart: ampoule's schema took host names of 254 and 255 characters that the parser refused, and the store was asked for a secret's value before its name was checked. Rejected for spile's parser.
- **The boundary log as a plain list,** covered only by the receipt's signature. A changed decision then fails the signature alone, which cannot say which decision changed. Rejected for the chain.
- **A catalog of packs in ampoule:** each pack's downloads, URLs and SHA-256 reviewed and shipped with the build, unpacked by ampoule, with a resolver that wrote a lock for a version the catalog lacked. Faster at a pack's first use, since it downloads and builds nothing in a VM. Rejected: it was a second way to get a toolchain beside potion's installers, a list kept current by hand, and an unpacker of vendors' archives that ampoule had to keep safe; potion now serves every project file the catalog served.
- **Packs kept in potion's store, their tree written and imaged at every run.** potion's store keeps a pack as a carboy image, which the guest does not mount. Writing the tree and the disk at every run cost seconds where the check of a stamped image costs a fraction of one (same measurement). Rejected for the image kept beside its stamp.
- **A guest image of ampoule's own,** Wolfi's packages for a small glibc system with the microVM's agent, pinned in `image/lock`, built reproducibly, fetched as a release archive, and checked by carboy's root digest under a stamp before each boot. It was the root of the microVM and, before the userland pack could be read in place, of the belljar tier. Rejected with the microVM ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)): potion's userland pack is a root with nothing of ampoule's own to build, pin or upload.
- **The microVM on a pinned libkrun** with eight patches of ampoule's own: the VM sandbox's machine until belljar's world met its bounds on every workload. Rejected ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)).
- **Secrets as environment variables.** They appear in the process list and in shell history. Rejected for the store and placeholders.
- **Debian as the base image.** Much larger than Wolfi's, and a second package installer. Rejected; potion's userland is Wolfi's too.
- **Ollama as an engine.** Its inference is llama.cpp's, and the runtime list of the chrysopoet principles does not name it. Rejected.

# ADR 0042: toolchain packs

Four specs, one question each. The results are in [ADR 0042](../../docs/adr/0042-toolchain-versions-resolved-on-the-users-machine.md).

| Spec | Measurement | Question | Runs |
|---|---|---|---|
| [`spec.toml`](spec.toml) | `toolchain-resolve` | What does it cost to resolve a pack (download, assemble, digest) on the user's machine, and is the tree digest the catalog's? | 3 packs, 3 runs each |
| [`spec-x86_64.toml`](spec-x86_64.toml) | `toolchain-resolve-x86_64` | The same for x86-64 packs, resolved on an aarch64 Mac | 3 packs, 2 runs each |
| [`task-spec.toml`](task-spec.toml) | `sandbox-task-packs` | How much slower is a build in the sandbox with packs than on the host? | host and sandbox, 5 runs each |
| [`task-ram-spec.toml`](task-ram-spec.toml) | `sandbox-task-ram` | Is the mount the cause: do packs copied into the guest's memory close the gap? | 5 setups, 5 runs each |

The first two read the tree digest with the pointer `/tree` of `ampoule-toolchain-catalog --json` (`ampoule-toolchain-catalog --schema` describes it), and record it as the text observation `tree_digest`. Compare it with the `tree` line of the pack in [`toolchains/catalog`](../../toolchains/catalog).

## The task specs

They run the task of [ADR 0014](../../docs/adr/0014-image-variants-and-a-rust-toolchain.md)'s spike 1: a copy of this project without `target` or `.git`, with its crates vendored (314 MB) and granted read-only at `/vendor`; a line appended to one file and a file added; `cargo test --workspace --offline --locked` with a cold target; the changeset must be exactly those two changes.

- **The project copy, the vendor folder and `run-packs.sh` are in `/tmp/ampoule-bench/task`,** which is not in this repository: rebuild it as the paragraph above says before running. `host` and `sandbox` of the second spec run `run-packs.sh`.
- **[`task/run.sh`](task/run.sh)** runs a mode of the task-ram spec: `host`, `sandbox` (packs mounted, 4 GiB), `mount-8g` (mounted, 8 GiB), `ram-8g` (the packs copied to `/tmp/tc` first, with the Zig scripts pointed at the copy) and `copy-8g` (only the copy). [`task/policy-8g.toml`](task/policy-8g.toml) is the 8 GiB policy.
- **Run the groups of one spec in one sitting,** on an idle machine: the host's time moves from day to day, and a comparison across days misleads.

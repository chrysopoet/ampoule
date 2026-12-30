# ampoule

Local hardware-isolated sandbox for AI coding agents on Apple silicon. Runs untrusted commands in a no-guest-kernel Linux process VM over a copy-on-write snapshot of a project (or under the host OS sandbox), keeping every write for review as a diff, enforcing default-deny egress with Keychain secret substitution, and sealing each run with a signed receipt.

Part of the [chrysopoet](https://github.com/chrysopoet) family.

Stage: public.

## Why ampoule

- **Writes wait for review.** A VM run's writes are a change set, and nothing reaches the project until it is applied.
- **Build output stays out of the review.** Files that the project's git ignore rules cover are left out unless the policy names them. A VM run is not even shown the ones a build tool tagged as a cache, such as cargo's `target/`, so a large build folder costs nothing at the start; the policy's `skip` hides any other path.
- **Each VM run is signed.** Its receipt records what the run was allowed to reach and did, signed with Ed25519 and ML-DSA-65 together.
- **Secrets stay in the Keychain.** On macOS a secret is kept in the Keychain, never in a file, and a run gives it only to the hosts its policy binds it to.
- **Each VM run reports its memory.** The `--json` output of a run gives the peak memory its world held.

### How it works

A VM run starts a Linux program in a world of [belljar](https://github.com/chrysopoet/belljar), a process VM with no guest kernel, rooted in ampoule's userland pack. The command sees the project through a copy, so its writes stay apart from the folder, and it reaches only the folders, hosts and secrets its [policy file](crates/ampoule-policy/README.md) grants. Network traffic goes through a host-side relay that allows the policy's hosts and no others; bind secrets only to [trusted destinations](crates/ampoule-relay/README.md#trusting-a-destination), as a guest can read any secret a permitted host echoes back. The [VM sandbox](crates/ampoule-vm/README.md) puts the parts together.

The native sandbox runs one program under the system's own sandbox. Both sandboxes start, watch and stop their programs through [sequester](https://github.com/chrysopoet/sequester), the supervisor, another product. Another product uses ampoule's libraries rather than its command, as its [consumer tests](crates/ampoule-consumer/README.md) show.

## Quick start

### Install

The VM sandbox runs on macOS on Apple silicon, where it is verified in behaviour; Linux and Windows do not offer it yet. Linux is built and checked, and its native sandbox needs Linux 6.12 or later.

**Homebrew (macOS Apple silicon):**

```sh
brew install chrysopoet/tap/ampoule
```

**Prebuilt macOS ARM64 GitHub Release archive:**

Download `ampoule-<version>-aarch64-apple-darwin.tar.gz` and `SHA256SUMS` from GitHub Releases, verify the checksum, extract to a prefix, and add its `bin/` directory to `PATH` (its helpers live in `libexec/` with the `com.apple.security.hypervisor` entitlement already signed):

```sh
tar -xzf ampoule-0.1.1-aarch64-apple-darwin.tar.gz -C ~/.local --strip-components=1
export PATH="$HOME/.local/bin:$PATH"
```

**Build from source (requires Rust 1.89 or later):**

```sh
git clone https://github.com/chrysopoet/ampoule
cd ampoule

rustup target add aarch64-unknown-none-softfloat   # macOS: belljar's sentry, for the VM sandbox
for c in ampoule-cli ampoule-hook ampoule-belljar ampoule-appsandbox ampoule-landlock; do
  CARGO_TARGET_DIR=target cargo install --locked --path crates/$c --root ~/.local
done
codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements ~/.local/bin/ampoule-belljar-runner   # macOS only
export PATH="$HOME/.local/bin:$PATH"  # ampoule and its helpers, side by side
```

`ampoule` locates its sandbox helpers beside the `ampoule` binary or in a sibling `../libexec` folder (following symlinks, never searching `PATH`). The first VM run builds and caches the userland pack, the root of every world. If `sandbox_unavailable` names the `com.apple.security.hypervisor` entitlement on Apple silicon, re-sign `ampoule-belljar-runner` with `crates/ampoule-belljar/hypervisor.entitlements` (or `share/ampoule/hypervisor.entitlements` in release archives).

### 30-second demo

In any Git repository on Apple silicon, run a command offline in a zero-config copy-on-write VM world, review writes, checkpoint/rewind bash mutations, or fan out parallel forks:

```sh
ampoule run -- sh -c 'echo hello > greeting.txt'
ampoule diff
ampoule apply    # or: ampoule discard

# Copy-on-write checkpoint/rewind (~20 ms) and parallel VM clones:
ampoule session run -- sh -c 'echo v1 > app.txt' && ampoule session checkpoint clean
ampoule session run -- sh -c 'rm -f app.txt' && ampoule session rewind clean
ampoule swarm --input 'echo branch-a' --input 'echo branch-b' -- /bin/sh
```

### Use

Run a macOS-native program under the host App Sandbox (time limits take `ms`, `s`, `m` or `h`):

```sh
mkdir tools && cd tools && printf 'hello, sandbox\n' > data.txt
printf '#!/bin/sh\necho "read $(wc -c < "$1") bytes" >&2\n' > read.sh && chmod +x read.sh
ampoule native run --folder . --file data.txt=./data.txt -- read.sh '{files}/data.txt'
```

## Explore further

- **Runnable blueprints:** [`chrysopoet-examples`](https://github.com/chrysopoet/chrysopoet-examples) includes end-to-end Sandboxed Agent Runner and Parallel Isolated Eval Runner demos.

- **Commands and formats:** `ampoule --help` lists commands, `ampoule ready native` / `ampoule ready vm --dir .` check prerequisites, and `ampoule schema` prints every `--json` output, input and error code.
- **Run and review guide:** [docs/runs.md](docs/runs.md) covers policies, inline `--allow-host`/`--secret`, session checkpoints, swarms, `--expect` previews and partial applies.
- **Coding-agent integration:** [ampoule-hook](crates/ampoule-hook/README.md) provides a `PreToolUse` Bash hook (`ampoule-hook hook`), installer (`ampoule-hook install`), compound shell runner (`ampoule exec` / `ampoule-hook run`) with automatic Rust/Go/Node/Python build seeds, and an MCP stdio server (`ampoule-hook mcp`).
- **Measurements:** product benchmarks live in [`measurements/ampoule/`](measurements/ampoule/README.md), [`measurements/potion/`](measurements/potion/README.md), [`measurements/local-swarms/`](measurements/local-swarms/README.md), and [`measurements/sandboxed-commands/`](measurements/sandboxed-commands/README.md).
- **Decisions:** the design is in [`docs/adr/`](docs/adr/), starting with [ADR cz6e](docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md).
- **Crates:** each crate in [`crates/`](crates/) has its own README.

## License

Dual-licensed under MIT or Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

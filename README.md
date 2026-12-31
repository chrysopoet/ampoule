# poet-sandbox

<img src="docs/emblem.svg" width="56" alt="poet-sandbox emblem" align="right">

Local hardware-isolated sandbox for AI coding agents on Apple silicon. Runs untrusted commands in a no-guest-kernel Linux process VM over a copy-on-write snapshot of a project (or under the host OS sandbox), keeping every write for review as a diff, enforcing default-deny egress with Keychain secret substitution, and sealing each run with a signed receipt.

Part of the [chrysopoet](https://github.com/chrysopoet) family. Track: **Start here** (also reachable as `poet sandbox`).

Stage: public.

## Why poet-sandbox

- **Writes wait for review.** A VM run's writes stay in a copy-on-write layer until you inspect `poet-sandbox diff` and run `poet-sandbox apply` or `poet-sandbox discard`.
- **Build output stays out of the review.** Ignored files and tagged caches such as `target/` are skipped automatically unless your policy names them.
- **Each VM run is signed.** Its receipt records what the run was allowed to reach and did, signed with Ed25519 and ML-DSA-65 via [poet-seal](https://github.com/chrysopoet/seal).
- **Secrets stay in the Keychain.** On macOS a secret lives in the Keychain and is substituted at the host proxy only for hosts bound in policy.
- **Fast checkpoint, rewind, and parallel forks.** Save named bash checkpoints, undo filesystem writes in milliseconds, or fan out isolated clones from one warm VM.

### How it works

A VM run starts a Linux program inside [poet-vm](https://github.com/chrysopoet/vm), a no-guest-kernel process VM rooted in `poet-sandbox`'s userland pack. Writes go to a private copy-on-write layer, and outbound traffic goes through [poet-proxy](https://github.com/chrysopoet/proxy), which allows only policy-named hosts. Bind secrets only to [trusted destinations](crates/poet-sandbox-relay/README.md#trusting-a-destination).

The native sandbox runs one host program under App Sandbox (macOS) or Landlock (Linux), supervised through [poet-proc](https://github.com/chrysopoet/proc). Libraries can embed the sandbox directly, as the [consumer tests](crates/poet-sandbox-consumer/README.md) show.

## Quick start

### Install

The VM sandbox runs on macOS on Apple silicon; Linux builds and runs its native Landlock sandbox (Linux 6.12+).

**Homebrew (macOS Apple silicon):**

```sh
brew install chrysopoet/tap/poet          # starter bundle (includes poet-sandbox)
# or standalone:
brew install chrysopoet/tap/poet-sandbox
```

**Prebuilt macOS ARM64 GitHub Release archive:**

Download `poet-sandbox-<version>-aarch64-apple-darwin.tar.gz` and `SHA256SUMS` from GitHub Releases, verify the checksum, extract to a prefix, and add `bin/` to `PATH`:

```sh
tar -xzf poet-sandbox-0.2.0-aarch64-apple-darwin.tar.gz -C ~/.local --strip-components=1
export PATH="$HOME/.local/bin:$PATH"
```

**Build from source (requires Rust 1.89 or later):**

```sh
git clone https://github.com/chrysopoet/sandbox
cd sandbox

rustup target add aarch64-unknown-none-softfloat   # macOS: poet-vm's sentry, for the VM sandbox
for c in poet-sandbox-cli poet-sandbox-hook poet-sandbox-engine poet-sandbox-appsandbox poet-sandbox-landlock; do
  CARGO_TARGET_DIR=target cargo install --locked --path crates/$c --root ~/.local
done
codesign -s - -f --entitlements crates/poet-sandbox-engine/hypervisor.entitlements ~/.local/bin/poet-sandbox-vm-runner   # macOS only
export PATH="$HOME/.local/bin:$PATH"
```

### Use

Run a macOS-native program under the host App Sandbox (or use `poet-sandbox run -- sh -c 'echo hello > greeting.txt'` in any Git repository for a copy-on-write Linux VM):

```sh
mkdir tools && cd tools && printf 'hello, sandbox\n' > data.txt
printf '#!/bin/sh\necho "read $(wc -c < "$1") bytes" >&2\n' > read.sh && chmod +x read.sh
poet-sandbox native run --folder . --file data.txt=./data.txt -- read.sh '{files}/data.txt'
```

## Explore further

- **Runnable blueprints:** [`chrysopoet/examples`](https://github.com/chrysopoet/examples) includes end-to-end Sandboxed Agent Runner and Parallel Isolated Eval Runner demos.
- **Commands and formats:** `poet-sandbox --help` groups Basics and Advanced commands, `poet-sandbox ready vm --dir .` checks prerequisites, and `poet-sandbox schema` prints every `--json` output and error code.
- **Run and review guide:** [docs/runs.md](docs/runs.md) covers policies, inline `--allow-host`/`--secret`, session checkpoints, swarms, `--expect` previews, and partial applies.
- **Coding-agent integration:** [poet-sandbox-hook](crates/poet-sandbox-hook/README.md) provides a `PreToolUse` Bash hook, compound shell runner (`poet-sandbox exec`), automatic build seeds, and an MCP stdio server.
- **Decisions & crates:** architecture decisions live in [`docs/adr/`](docs/adr/) and each crate in [`crates/`](crates/) has its own README.

## License

Dual-licensed under MIT or Apache-2.0. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

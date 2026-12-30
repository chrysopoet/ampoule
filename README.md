# ampoule

ampoule runs a command in a sandbox, so it reaches only the files, hosts and secrets its caller grants: in a world with no guest kernel over a copy of a project, or under the system's own sandbox. A VM run returns the command's writes as changes to review, with a signed receipt of what the run was allowed to reach and did.

Part of the [chrysopoet](https://github.com/chrysopoet) family.

Stage: incubating.

## Why ampoule

- **Writes wait for review.** A VM run's writes are a change set, and nothing reaches the project until it is applied.
- **Build output stays out of the review.** Files that the project's git ignore rules cover are left out unless the policy names them. A VM run is not even shown the ones a build tool tagged as a cache, such as cargo's `target/`, so a large build folder costs nothing at the start; the policy's `skip` hides any other path.
- **Each VM run is signed.** Its receipt records what the run was allowed to reach and did, signed with Ed25519 and ML-DSA-65 together.
- **Secrets stay in the Keychain.** On macOS a secret is kept in the Keychain, never in a file, and a run gives it only to the hosts its policy binds it to.
- **Each VM run reports its memory.** The `--json` output of a run gives the peak memory its world held.

### How it works

A VM run starts a Linux program in a world of [belljar](https://github.com/chrysopoet/belljar), a process VM with no guest kernel, rooted in ampoule's userland pack. The command sees the project through a copy, so its writes stay apart from the folder, and it reaches only the folders, hosts and secrets its [policy file](crates/ampoule-policy/README.md) grants. Network traffic goes through a host-side relay that allows the policy's hosts and no others. The [VM sandbox](crates/ampoule-vm/README.md) puts the parts together.

The native sandbox runs one program under the system's own sandbox. Both sandboxes start, watch and stop their programs through [sequester](https://github.com/chrysopoet/sequester), the supervisor, another product. Another product uses ampoule's libraries rather than its command, as its [consumer tests](crates/ampoule-consumer/README.md) show.

Bind secrets only to [trusted destinations](crates/ampoule-relay/README.md#trusting-a-destination).
The guest can read any secret a permitted host sends back in its response.

## Quick start

### Install

You need the Rust toolchain (1.89 or later). The VM sandbox runs on macOS on Apple silicon, where it is verified in behaviour; Linux and Windows do not offer it yet. Linux is built and checked, and its native sandbox needs Linux 6.12 or later.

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

The helpers must stay beside `ampoule`: a run looks for them in the same folder, so one `--root` takes all four crates, and one target folder builds them once. The first VM run builds the userland pack, the root of every world, and keeps it.

On Apple silicon, if `sandbox_unavailable` names the `com.apple.security.hypervisor` entitlement, repeat the signing step above on the installed runner. Replacing the binary also replaces its signature.

### Use

Time limits take a positive whole number with `ms`, `s`, `m` or `h`. The command refuses a limit that exceeds the system clock's range before starting the program.

Run a program over a file the sandbox is granted. The program is named without `./`, and it reads only what the command grants.

```sh
mkdir tools && cd tools
printf 'hello, sandbox\n' > data.txt
printf '#!/bin/sh\necho "read $(wc -c < "$1") bytes" >&2\n' > read.sh && chmod +x read.sh
ampoule native run --folder . --file data.txt=./data.txt -- read.sh '{files}/data.txt'
```

```text
read       15 bytes
ampoule: the program ended: exit code 0, peak memory 1.4 MiB
ampoule: the program could use the GPU without --gpu: this system's sandbox cannot withhold it
ampoule: the program could make a socket in its own folder without --socket: this system's sandbox cannot withhold it
```

## Check and review runs

In any Git repository on Apple silicon, run a command offline in a CoW world with zero configuration and review its writes before applying them:

```sh
ampoule run -- sh -c 'echo hello > greeting.txt'
ampoule diff
ampoule apply    # or: ampoule discard
```

Checkpoint and rewind bash writes inside a session (`ampoule session run`, `ampoule session checkpoint`, `ampoule session rewind`), or fan out parallel warm-world clones and speculative forks (`ampoule swarm`, `ampoule fork`). Grant temporary hosts or host-bound secrets inline with `--allow-host HOST` and `--secret NAME=HOST`, and verify any run's signature with `ampoule --json run -- <cmd> | ampoule receipt verify`. Use `ampoule ready native` or `ampoule ready vm --dir .` to check prerequisites. The [run and review guide](docs/runs.md) covers policies, checkpoints, swarms, `--expect` previews and partial applies.

## Coding-agent integration

For coding agents, [ampoule-hook](crates/ampoule-hook/README.md) provides a `PreToolUse` Bash hook (`ampoule-hook hook`), one-command hook installer (`ampoule-hook install`), generic compound shell runner (`ampoule exec` / `ampoule-hook run`) with automatic read-only build seeds for Rust, Go, Node and Python, and a JSON-RPC 2.0 MCP stdio server (`ampoule-hook mcp`):

```sh
ampoule-hook install --settings .agent/settings.json --dry-run
ampoule exec -- "cd crates/foo && cargo test | tail -n 20"
ampoule-hook mcp
```

## Explore further

- **Commands and formats:** `ampoule --help` lists the commands, and `ampoule schema` prints every `--json` output, each input and every error code.
- **Decisions:** the design is in [`docs/adr/`](docs/adr/), starting with [ADR cz6e](docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md).
- **Crates:** each crate in [`crates/`](crates/) has its own README.

## License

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

A VM run starts a Linux program in a world of [belljar](https://github.com/chrysopoet/belljar), a process VM with no guest kernel, rooted in potion's userland pack. The command sees the project through a copy, so its writes stay apart from the folder, and it reaches only the folders, hosts and secrets its [policy file](crates/ampoule-policy/README.md) grants. Network traffic goes through a host-side relay that allows the policy's hosts and no others. The [VM sandbox](crates/ampoule-vm/README.md) puts the parts together.

The native sandbox runs one program under the system's own sandbox. Both sandboxes start, watch and stop their programs through [sequester](https://github.com/chrysopoet/sequester), the supervisor, another product. Another product uses ampoule's libraries rather than its command, as its [consumer tests](crates/ampoule-consumer/README.md) show.

## Quick start

### Install

You need the Rust toolchain (1.89 or later). The VM sandbox runs on macOS on Apple silicon, where it is verified in behaviour; Linux and Windows do not offer it yet. Linux is built and checked, and its native sandbox needs Linux 6.12 or later.

```sh
mkdir chrysopoet && cd chrysopoet
for p in ampoule workroom sequester spile touchmark potion carboy belljar; do git clone https://github.com/chrysopoet/$p $p/src; done
cd ampoule/src

rustup target add aarch64-unknown-none-softfloat   # macOS: belljar's sentry, for the VM sandbox
for c in ampoule-cli ampoule-belljar ampoule-appsandbox ampoule-landlock; do
  CARGO_TARGET_DIR=target cargo install --locked --path crates/$c --root ~/.local
done
codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements ~/.local/bin/ampoule-belljar-runner   # macOS only
export PATH="$HOME/.local/bin:$PATH"  # ampoule and its helpers, side by side
```

The helpers must stay beside `ampoule`: a run looks for them in the same folder, so one `--root` takes all four crates, and one target folder builds them once. The first VM run builds potion's userland pack, the root of every world, and keeps it.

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

## Review a kept copy

Set `id` to an ID from `ampoule kept list`. Save a preview outside the project. Check the source, operation, selected paths and descendants before continuing.

```sh
ampoule kept show "$id"
ampoule kept apply "$id" docs --dry-run --json > "$HOME/ampoule-review.json"
ampoule kept apply "$id" docs --expect "$HOME/ampoule-review.json"
```

Use the same options for `discard` and `delete`. Deletion removes the entire copy. Bulk operations need confirmation or `--yes`. Named discard restores the source version even on a conflict. Bulk discard skips conflicts. The preview binds the operation, requested paths and the copy's full pending listing, including entry change times. A change elsewhere in the listing can require a fresh preview. Source edits can still cause per-path conflicts.

On apply exit 2 with a JSON result, read `applied`, `refused`, `status`, `remaining` and `inspect`. Keep your source edits. Inspect the remaining changes, reconcile conflicts and preview again. If you choose the source version for one path, discard only that path in the copy. Retry only the remaining paths by name. A later source edit to a previously applied path can make it appear again as a conflict in a bulk apply. An error on stderr before a result requires correcting the request first.

## Explore further

- **Commands and formats:** `ampoule --help` lists the commands, and `ampoule schema` prints every `--json` output, each input and every error code.
- **Decisions:** the design is in [`docs/adr/`](docs/adr/), starting with [ADR cz6e](docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md).
- **Crates:** each crate in [`crates/`](crates/) has its own README.

## License

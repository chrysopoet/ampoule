# ampoule

ampoule runs a command in a sandbox, so it reaches only the files, hosts and secrets its caller grants: in a Linux microVM over a copy of a project, or under the system's own sandbox. A VM run returns the command's writes as changes to review, with a signed receipt of what the run was allowed to reach and did.

Part of the [chrysopoet](https://github.com/chrysopoet) family.

Stage: incubating.

## Why ampoule

- **Writes wait for review.** A VM run's writes are a change set, and nothing reaches the project until it is applied.
- **Build output stays out of the review.** Files that the project's git ignore rules cover are left out unless the policy names them.
- **Each VM run is signed.** Its receipt records what the run was allowed to reach and did, signed with Ed25519 and ML-DSA-65 together.
- **Secrets stay in the Keychain.** On macOS a secret is kept in the Keychain, never in a file, and a run gives it only to the hosts its policy binds it to.
- **Each VM run reports its memory.** The `--json` output of a run gives the peak memory its world held.

### How it works

A VM run starts a Linux microVM from a pinned guest image. The command sees the project through a copy, so its writes stay apart from the folder, and it reaches only the folders, hosts and secrets its [policy file](crates/ampoule-policy/README.md) grants. Network traffic goes through a host-side relay that allows the policy's hosts and no others. The [VM sandbox](crates/ampoule-vm/README.md) puts the parts together.

The native sandbox runs one program under the system's own sandbox. Both sandboxes start, watch and stop their programs through [sequester](https://github.com/chrysopoet/sequester), the supervisor, another product. Another product uses ampoule's libraries rather than its command, as its [consumer tests](crates/ampoule-consumer/README.md) show.

## Quick start

### Install

You need the Rust toolchain (1.89 or later). The VM sandbox is verified in behaviour on macOS on Apple silicon. Linux is built and checked, and its native sandbox needs Linux 6.12 or later. On macOS the VM sandbox also needs Xcode's command line tools and Homebrew, for libkrun.

```sh
mkdir chrysopoet && cd chrysopoet
for p in ampoule workroom sequester spile touchmark potion carboy belljar; do git clone https://github.com/chrysopoet/$p $p/src; done
cd ampoule/src

brew install lld dtc                     # macOS: libkrun's build tools
rustup target add aarch64-unknown-none-softfloat   # macOS: belljar's sentry, for the belljar tier
libkrun/build                            # macOS: ampoule's pinned libkrun, into ~/.chrysopoet/ampoule/libkrun
cargo build --release -p ampoule-cli -p ampoule-krun -p ampoule-belljar -p ampoule-appsandbox -p ampoule-landlock
codesign -s - -f --entitlements crates/ampoule-krun/hypervisor.entitlements target/release/ampoule-krun-runner         # macOS only
codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements target/release/ampoule-belljar-runner   # macOS only
export PATH="$PWD/target/release:$PATH"  # ampoule and its helpers, side by side
```

The helpers must stay beside `ampoule`: a run looks for them in the same folder, so a plain `cargo install` of the command is not enough. The guest image is fetched on the first VM run; nothing to build.

### Use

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

## Explore further

- **Commands and formats:** `ampoule --help` lists the commands, and `ampoule schema` prints every `--json` output, each input and every error code.
- **Decisions:** the design is in [`docs/adr/`](docs/adr/), starting with [ADR cz6e](docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md).
- **Crates:** each crate in [`crates/`](crates/) has its own README.

## License

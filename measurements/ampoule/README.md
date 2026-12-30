# ampoule's measurements

The ledgerbook specs behind the figures in ampoule's [ADRs](../../docs/adr/README.md) and its [former ADRs](https://github.com/chrysopoet/chrysopoet). They were moved out of ampoule's repository on 2026-12-08. Each folder is one ADR's measurements; every run is recorded with ledgerbook, so a figure is read back from the store, not from a file here. The results are in the ADRs, not in these READMEs.

| Folder | Measures | ADR |
|---|---|---|
| [`adr-0036`](adr-0036/README.md) | Resolving a toolchain pack, and a build with packs mounted or copied | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`adr-0054`](adr-0054/) | A changeset as a git patch or branch, against git itself | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`adr-0056`](adr-0056/) | A world's start with the workspace cloned or given as a layer, on 10,000 to 1,000,000 entries. The clone cell runs a release build of ampoule at `c1941ab` in a worktree at `a separate baseline worktree` | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`file-read`](file-read/) | Read time in a world: one file of 1 MiB to 1 GiB (overlay, share, upper layer, host), the cost per file over 100,000 small files, the guest read-ahead, and the changes that cut it, each before and after (`noopen-spec`, `noxattr-spec`, `recent-spec`, `noovr-spec`, `cachedir-spec`, `noflush-spec`, `readahead-image-spec`); `final-*-spec` repeat the first three on the final build and image. Measurements `file-read-single`, `file-read-latency`, `file-read-readahead`, `file-read-noopen`, `file-read-noxattr`, `file-read-recent`, `file-read-noovr`, `file-read-cachedir`, `file-read-noflush`, `file-read-readahead-image`, and `layer-read` for the final run | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md), [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md), [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md), [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`adr-0066`](adr-0066/) | The first read of a secret from the Keychain in a process, against the file it replaced (measurement `keychain-read`) | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`adr-0068`](adr-0068/) | The round trip of a small message over a channel to a guest, and with Nagle left on (measurement `channel-round-trip`) | [34ff](../../docs/adr/2026-12-06-003623-34ff-how-other-products-use-the-vm-sandbox.md) |
| [`adr-0070`](adr-0070/) | What a world holds after its guest frees memory or reads a file, and after a Rust test build: the runner's footprint with libkrun's default mode, with replace mode, and with the agent that drops the file cache (measurements `vm-memory-return`, `vm-memory-build`) | [494k](../../docs/adr/2026-12-08-145326-494k-the-vm-runner-its-errors-memory-and-workspace-walk.md) |
| [`libkrun-readdir`](libkrun-readdir/) | What the patch to libkrun's listing of special files costs, on 100,000 entries (measurement `libkrun-listing`) | [cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) |
| [`former-adr-0005`](former-adr-0005/README.md) | The cost of N worlds at once | [former 0005](https://github.com/chrysopoet/chrysopoet) |
| [`former-adr-0006`](former-adr-0006/README.md) | N concurrent Rust builds in the VM sandbox; its policy names the Zig pack, which ampoule no longer has | [former 0006](https://github.com/chrysopoet/chrysopoet) |

## Running one

From the root of ampoule's checkout, so the runs go to ampoule's workspace, with a release build (`cargo build --release`) and `ledgerbook` on the `PATH`; `CHRYSOPOET` is this repository's root:

```sh
ledgerbook spec check $CHRYSOPOET/measurements/ampoule/adr-0036/spec.toml   # lists the cells; runs nothing
ledgerbook spec run $CHRYSOPOET/measurements/ampoule/adr-0036/spec.toml     # runs every cell and records every run
ledgerbook summary --measurement toolchain-resolve --observation wall_time
```

`ledgerbook --help` and `ledgerbook schema` describe the spec format and the observations every run records.

## Before you run

- **The specs hold absolute paths** to the build and to the files they use, as the commands in a spec do not run through a shell. Change them to your checkout.
- **A spec's `[conditions]` say what it ran on** (machine, build, image). Update them when you run on another machine, so the runs are not mixed with these.
- **Close other work first.** The builds use every processor, and a loaded machine changes the result.

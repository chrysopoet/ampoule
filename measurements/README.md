# Measurements

The specs behind the figures in ampoule's ADRs. Each folder is one ADR's measurements; every run is recorded with ledgerbook, so a figure is read back from the store, not from a file here. The results are in the ADRs, not in these READMEs.

| Folder | Measures | ADR |
|---|---|---|
| [`adr-0039`](adr-0039/README.md) | The cost of N worlds at once | [0039](../docs/adr/0039-many-worlds-at-once.md) |
| [`adr-0041`](adr-0041/README.md) | N concurrent Rust builds in the VM sandbox | [0041](../docs/adr/0041-many-worlds-at-once-building.md) |
| [`adr-0042`](adr-0042/README.md) | Resolving a toolchain pack, and a build with packs mounted or copied | [0042](../docs/adr/0042-toolchain-versions-resolved-on-the-users-machine.md) |

## Running one

From the root of this repository, with a release build (`cargo build --release`) and `ledgerbook` on the `PATH`:

```sh
ledgerbook spec check measurements/adr-0042/spec.toml   # lists the cells; runs nothing
ledgerbook spec run measurements/adr-0042/spec.toml     # runs every cell and records every run
ledgerbook summary --measurement toolchain-resolve --observation wall_time
```

`ledgerbook --help` and `ledgerbook schema` describe the spec format and the observations every run records.

## Before you run

- **The specs hold absolute paths** to the build and to the files they use, as the commands in a spec do not run through a shell. Change them to your checkout.
- **A spec's `[conditions]` say what it ran on** (machine, build, image). Update them when you run on another machine, so the runs are not mixed with these.
- **Close other work first.** The builds use every processor, and a loaded machine changes the result.

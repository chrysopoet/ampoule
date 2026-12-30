# compare-install

potion ADR p2vx, plan item `comparison-with-alternatives`: the first install and the install with the
tool's cache kept, of one toolchain per kind, by potion, mise and Nix, on the Mac. Run with
`ledgerbook spec run install.toml`; each cell's program prints one JSON run.

| Program | Measures | `first` | kept |
|---|---|---|---|
| `time-potion.sh KIND VERSION first\|cached` | ampoule's `packs` example (`install_ms` is its `fetch_ms`: the install in the VM and the keep) | empty store | the kind's store, filled once |
| `time-mise.sh KIND VERSION first\|kept` | `mise install` with its own data and cache under `/tmp/potion-compare-mise` | folder removed | folder kept |
| `time-nix.sh ATTR first\|kept` | `nix build nixpkgs#ATTR` | removes the toolchain's own store path only | path in place |
| `time-host-pack.sh KIND VERSION DIGEST` (spec `host-pack.toml`) | the Linux archive untarred on the host with permissions kept, on the case-sensitive volume, and the folder's digest, from a one-off program that calls `carboy::build::digest` (`installed` is true when it equals the VM pack's) | none | none |
| `vmprof CELL` (spec `vm-phases.toml`, source in `vmprof/`; build it with `cargo build --release` there and copy or link it to `/tmp/vmprof/target/release/vmprof`) | one Go install in ampoule's install world, cut at a step: boot, download, checksum, untar in the guest, the full script, and the full script that fails so nothing is applied | none | none |
| `time-steps.sh KIND` (spec `steps.toml`) | the host-only steps of a first install on the macOS archive: discover, download, checksum, untar | none | none |

## Warm comparisons

Build `cargo build --offline --locked --release --bin warm` in `vmprof`.
Set `WARM_VOLUME` to an absolute path on disposable case-sensitive storage.
Under it create `node`, `python` and `go` stores with the Linux arm64 image
named `PIN.img` for each pin in `warm.toml`. Copy the matching immutable pack
or use `vmprof/target/release/warm seed STORE PIN FOLDER` on an extracted
pack with permissions preserved. For Python 3.13.18 the 20261026 standalone
archive must retain its top-level `python` folder. Check the release checksum
before extracting with `tar -p --no-same-owner`.

Run `ledgerbook spec run warm.toml` here. Both paths check the same pin,
emit a disk and sidecar, hash them and remove temporary outputs. The tree
path recreates the folder and disk. The direct path reuses the fully checked
disk and writes the sidecar. Compare Ledgerbook wall time including cleanup.
The cached `time-potion.sh` uses the direct path for these three pins.
The VM phase script covers cold installs only.

## Python release lookup

On Apple Silicon, set `PY_RUNNER` to an absolute path to the signed
Ampoule Belljar runner and `PY_TRIALS` to a disposable case-sensitive APFS
directory. Set `PY_TEST_HOME` to an absolute disposable directory. Copy the
Ampoule toolchain store's `root.lock` and corresponding userland pack
directory (2026.12.22) into `$PY_TEST_HOME/.chrysopoet/ampoule/toolchains`.
The fixture uses an in-memory receipt key. Allow access to the two hosts
in Potion's Python plan. Run from this directory.

```sh
cargo build --locked --release --manifest-path vmprof/Cargo.toml --bin release_walk
ledgerbook spec run release-walk.toml
ledgerbook spec run release-phases.toml
ledgerbook spec run release-apply.toml
```

Boot runs a no-op. Walk executes the production script up to archive
selection and checks the expected release. Full installs the complete pack.
Pinned substitutes the known tag and checksum in this fixture alone.
Both installations retain the archive checksum check and must produce the
same expected tree digest in a new store. The timer includes guest startup,
script execution, application of changes and, for installations, publication.
Compare walk with boot and full with pinned. Network caches may be warm.

The phases comparison uses the fixed release throughout. Download stops
after checksum verification. Unpack also extracts and checks the top folder.
These two controls use guest temporary storage and leave no host output.
Pinned uses the real workspace, applies changes and keeps the image.
For pinned, subtract world_ms from install_ms within a run to isolate
publication and the digest assertion. Comparing unpack with pinned also
changes the guest filesystem, so that gap cannot isolate application alone.

The apply comparison uses the same fixed installer through cleanup. Both
stop groups check for an executable Python, exit 73 and require an empty host
folder. Compare `temp-stop` with `work-stop` for the effect of workspace
tracking and the guest filesystem. Compare `work-stop` with `pinned` on
`world_ms` for the successful apply path, including any difference in teardown.
Only `pinned` publishes and checks the tree digest. All three include network
time. Run the offline control with `cargo test --locked --offline --manifest-path
vmprof/Cargo.toml --bin release_walk` first.

To remove network variability, point `PY_ARCHIVE` at the unmodified
`cpython-3.13.18+20261026-aarch64-unknown-linux-gnu-install_only_stripped.tar.gz`
from the 20261026 release. Run `ledgerbook spec run release-apply-offline.toml`.
All groups start with the same staged archive and an empty host allowlist.
The guest copies it in place of the download and checks its SHA-256 before
extraction. Staging is outside `world_ms`, which includes importing the
workspace. The fixture is removed before publication or the empty-folder check.
Compare `temp-success` with `temp-stop` to check the success path with no
workspace output. Both extract the full tree in the guest temporary folder.

## Limits
- The older Nix comparison uses the host store, so its `first` keeps dependencies (the C
  library and others) and is a lower bound. For Node 24.22.3 use the separate
  first and empty store comparison in Potion's
  `crates/potion-consumer/measurements/nix-node`. It uses disposable stores.
- potion's install runs in a VM, so its `first` includes the VM's start.
- Linux, Windows and x86_64 are not measured.
- asdf and devcontainer are in the field check only.

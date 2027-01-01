# Worlds

Measure virtual machine setup and execution. Follow the platform, signing and input requirements in each spec. Compare only runs with matching guest inputs and successful exits.

From the repository root validate each spec, starting with `ledgerbook spec check crates/ampoule-vm/measurements/worlds/world-build.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

## Starting a world

On Apple Silicon with the userland test pack in `POET_SANDBOX_TEST_TOOLCHAINS`, build
the runner and the instrumented client from the same checkout. The fixture
ad hoc signs the release runner, so use a local test build and one worker.

```sh
cargo build --release --locked --bin ampoule-belljar-runner
cargo test --release --locked -p ampoule-cli --features start-profile --test cli --no-run
# Set CLI_TEST to the absolute path of the printed test executable.
export CLI_TEST POET_SANDBOX_TEST_TOOLCHAINS
ledgerbook spec run crates/ampoule-vm/measurements/worlds/start-path.toml
```

Each sample has its own home, one project file and a cloned root pack.
`first` measures its first command. For `warm`, one successful invocation
precedes the timed command, in a separate process. Both use a new VM.
Neither establishes a cold disk cache. The test validates the JSON after
the child exits. Use the `total` observation for the CLI. Ledgerbook's
wall time also includes fixture setup, runner signing and test cleanup.

The CLI records elapsed nanoseconds from entry through argument handling,
VM setup, policy and preparation. Opening the session spans three intervals.
`before_boot` includes runner checks, workspace setup and constructing the world.
`boot` surrounds `boot_checked`. `after_boot` includes the remaining wait for
pack verification, which can run concurrently with boot. Then come command
execution, session finish, report and signed document creation, and cleanup
through output. `outside` is the residual including process launch, profile
output, exit and the parent collecting output. The parts sum to the total
for an individual command. Their separate medians need not add up.

## Runner polling and first image

`startup-variants.toml` measures wall time through CLI exit. Use a disposable
checkout at 8089c28 beside the same dependencies. In each clean build apply
the indicated patches from this folder with `git apply --unidiff-zero` at
that exact revision. Build with
`cargo build --offline --locked --release --bin ampoule --bin ampoule-belljar-runner`.
Copy the two binaries from `target/release` to the corresponding directory
under a private absolute `BIN_ROOT`. Sign each copy of the runner using
`codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements`.

| Directory | Patches |
| --- | --- |
| fixed | none |
| wait | startup-wait.patch |
| image | startup-image.patch |
| both | both |

Use an isolated home at `$BIN_ROOT/home` with the 2026.12.22 aarch64
userland pack and root lock. Register its `project` folder with workroom,
including an empty `.git` and `notes.txt` containing `before`. Use a private
`policy.toml` in the home with 512 MiB, two CPUs and no external grants.
Before timing, warm each binary with a VM command that checks the contents
and writes a private change. Require one reported edit and unchanged host
bytes. Check that exit 9 fails the zero exit gate. Use the same home for
all arms. Remove the isolated home's receipt key before releasing scratch.
Compare each single change to fixed with Ledgerbook on `wall_time`. The
combined arm alone cannot establish the value of either individual change.

## Idle sessions

Build the release runner and CLI test as for startup, omitting
`--features start-profile`. Use the same environment and run `idle.toml`.
The guest writes and removes 32 MiB before the first sample. The test
either closes the session or keeps it open, waits one second and checks
the identity of the still-running child or the disappearance of its PID.
The host changes a file. Wake time starts just after the host write and
ends at the exit event for a read that must return the new bytes. The
fresh arm includes launching the replacement CLI and session. Both omit
final teardown. The busy cells keep two host threads computing through
the reply. This load does not simulate system memory pressure.

RSS comes from macOS `ps` for the runner alone. It includes shared mappings
and cannot measure unique or reclaimed physical pages. Zero for a closed
session means its former runner has exited. The old `vm-memory-return`
batch `20261209T095346-df1a` used libkrun 1.19.8-ampoule.7. Its idle medians
of 116.5 to 116.9 MiB describe a different VM and workload. Keep them out
of comparisons with these Belljar sessions.

## Package and build seeds

Use the idle test build and one worker. Run
`ledgerbook spec run crates/ampoule-vm/measurements/worlds/build-seeds.toml`.
The fixture uses the installed root, Rust 1.100.1 with the 2026.12.21
linker pack, and Node 26.14.0. Setup in every trial needs the public Cargo
or npm registry. It fetches a locked dependency and makes two seed images
in a private workspace. npm lifecycle scripts are disabled.

The timed run starts a separate CLI and guest. Clean runs fetch again.
Package runs build or install offline. Built runs also use a target tree
or an installed module tree. Cargo still checks freshness. The rebuilt
count records a compiler message for itoa or invocation of npm ci.
Peak comes from that run's usage. Network events count receipt decisions.
Transfer sizes are unknown. Setup, seed creation and cleanup are outside the
reported run interval and inside Ledgerbook's whole process wall time.

Only this caller selects seeds. It holds source, environment and flags
fixed and changes one key field per rejection test. Those tests change
metadata, without executing other toolchains or targets. A general caller
must also bind source and all build inputs and trust the seed producer.

## Linux ARM64 target outputs

Use the same release test setup as for idle sessions. In an empty
`TARGET_DIR`, verify the following Go 1.27.4 archives against the
[Go release index](https://go.dev/dl/). Save them as `darwin.tgz` and
`linux.tgz` and extract into `darwin` and `linux` respectively.

| Archive | SHA-256 |
| --- | --- |
| go1.27.4.darwin-arm64.tar.gz | 91a44a2b8a716600ad94a4f143e156116620db8828086a6e3602291be9bd0bb4 |
| go1.27.4.linux-arm64.tar.gz | 3392582988a273a87ab5043ee1b2c9c17a2c3c00580bf9326c47a2e0aaaeac92 |

Export `TARGET_DIR` as an absolute path. From the repository root run
`ledgerbook spec run crates/ampoule-vm/measurements/worlds/target.toml`.
The native compiler cross-compiles on macOS. An ephemeral smolvm Debian
trixie-slim VM reads only the Linux archive tree. Belljar uses the Go pack
named in the spec with the locked userland. The Debian image tag can move.
All three use the release's standard library and cmd/gofmt without cgo or
module downloads. The Linux environments also run a formatting check.

Compare SHA-256 of the sorted import paths, executable and fixed build ID
control separately. Require one value across all groups per observation.
The control must differ from the ordinary build. The import list alone
cannot establish source or executable equality. Keep failed comparisons
with their exact platform versions.

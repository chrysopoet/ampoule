# Worlds

Measure virtual machine setup and execution. Follow the platform, signing and input requirements in each spec. Compare only runs with matching guest inputs and successful exits.

From the repository root validate each spec, starting with `ledgerbook spec check crates/ampoule-vm/measurements/worlds/world-build.toml`. Review inputs and limits before running. Keep run data in Ledgerbook.

## Starting a world

On Apple Silicon with the userland test pack in `AMPOULE_TEST_TOOLCHAINS`, build
the runner and the instrumented client from the same checkout. The fixture
ad hoc signs the release runner, so use a local test build and one worker.

```sh
cargo build --release --locked --bin ampoule-belljar-runner
cargo test --release --locked -p ampoule-cli --features start-profile --test cli --no-run
# Set CLI_TEST to the absolute path of the printed test executable.
export CLI_TEST AMPOULE_TEST_TOOLCHAINS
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

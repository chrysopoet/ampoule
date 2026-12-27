# ampoule-belljar

The VM sandbox's machine: an adapter of the machine port of [`ampoule-sandbox`](../ampoule-sandbox/README.md) whose guest runs each command in belljar's process VM, with no guest kernel ([ADR nbn5](../../docs/adr/2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). It depends on `sequester`, `ampoule-sandbox`, `ampoule-upper`, `ampoule-wire`, belljar (`belljar`, `belljar-hvf`) and carboy (`carboy`, `carboy-fs`, `carboy-walk`), and must not depend on any other adapter: the program that starts the runner is given by the caller.

## What it does

For a kept client that requires one named credential, `wake::dispatch`
resolves current host rules and a monotonic expiry before calling the
adapter. It passes only that host and binding to the adapter. The caller
supplies fresh authority, serializes policy changes through dispatch and
stops active relays on revocation. A snapshot provides no authority. This
helper is opt-in and does not change ordinary command dispatch.

`BelljarMachine::new(program, runner)` is a `Machine`. `boot` starts the runner with the caller's `Program`, as a service, and waits until it answers a ping. Use `boot_checked` of the core to get a guest that may run a command.

| Item | Is |
|---|---|
| `BelljarMachine` | The `Machine`. `with_socket_folder` and `with_boot_timeout` change where each guest's socket and scratch folder go (keep the path short: 104 bytes on macOS) and how long the runner may take to pack the world and answer |
| `ampoule-belljar-runner` | The binary that holds one guest's VM, or one clone's, and answers the host on a Unix socket until it is stopped. `--help` prints its protocol and exit codes. Its command line is `protocol::RunnerLine`: a world's (`RunnerArgs`, `--root`) or a clone's (`CloneArgs`, `--clone STATE --image IMAGE [--priority normal|utility|background]`, the clone's world at that belljar priority, `normal` if not given), and starts with `--protocol N` (`protocol::PROTOCOL`); its exit codes are `protocol::EXIT_*`. With `EXIT_PROTOCOL` its standard error is its own protocol number, alone |
| `protocol` | The runner's command line, its requests beside the wire's (`Asked` includes `Keep`, `Clone` and `CheckedClone`) and its answers (`Pong`, `Checked`, `Output`, `Peak`, `Ran`, `Kept`). Each uses one frame. A run sends `Output` pieces of at most `OUTPUT_PIECE` bytes and a `Peak` frame before `Ran`. |
| `compose` | The world's image as a carboy `Source`: the root folder with each grant's folder at its guest path, each disk's image (`ImageSource`), and a layer's overlay (`OverlaySource`) |
| `command` | Finding a program in the image as a shell would, and the environment a command starts with |
| `terminal` | A terminal command's pseudo-terminal (`Pty`, its `Controller`), and the keys that send signals (`signal_of`) |
| `apply` | Writing a run's layer changes to the folders they belong to, and under an overlay into its upper folder. A folder that holds another target's host folder, such as a seed's folder in the upper folder, is never removed or made a link, so no change takes that target with it or leads its writes out of its folder. `seed_folder` and `check_seed_folder` make, and check, the folders from the upper folder to a seed's, refusing a file or a link on the way |
| `runner` | The runner's loops over any belljar `Platform`: a world's (`serve`) and a clone's (`serve_clone`) |
| `seed` | `write_seed`: a seed's image (ADR zkbg), one carboy image of what a guest sees at a path of a layer's upper folder, or of only the paths named under it (the others listed as missing), written atomically with mode 0600. Links are kept as links and never followed; devices, pipes and sockets are left out; a whiteout is no entry. No folder of the upper folder's own at the path, or a link or a file on the way, is `seed_source_missing`. It lives here because it reads the upper folder in overlayfs's form, as `compose` does |

## What a guest gets

- **One carboy image of the root, the grants and the disks,** packed by the runner when it starts, in its scratch folder. A grant's folder lies at its guest path, over what the root has there. A disk (a pack, `--disk IMAGE GUEST`) is a carboy image: the runner maps it once and places it at its guest path, read-only, as one of carboy's shared images, its bytes left in its own image and no folder written out; its sidecar is not read ([ADR kk9u](../../docs/adr/2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). `compose::ImageSource` reads such an image as carboy's `Source`.
- **A root image** (`--root-image IMAGE`, such as potion's userland pack's): the root folder is its upper folder, in overlayfs's form, and the image is shared image 0, read in place, the disks after it. The world's writes and removals outside its grants reach the root folder as an upper folder takes them (`apply::Lower::Image`), and a refresh before a command lists again only the folders that lie in a host folder.
- **A layer's overlay** (`World::overlay`, `--overlay TARGET LOWER UPPER`): the world sees at its target the lower folder under the upper one, read as overlayfs reads them (`compose::OverlaySource`): an upper entry hides the lower one, a whiteout hides it and shows nothing, an opaque folder hides every lower entry under it, and the guest's mode is the one `ampoule-upper` reads. The two grants that hold the folders are not packed; the start checks see them and the target, read-write. A run's changes under the target go into the upper folder in the same form ([`ampoule-upper`](../ampoule-upper/README.md)): a removed path the lower folder has becomes a whiteout, the folders a change lies in are copied up with the lower folder's mode, and a folder made where a path was removed, or over a lower entry that is no folder, is opaque. A FIFO or a socket node the run made is made at its path as a node of its kind, with its mode, as overlayfs keeps one in an upper folder; a changeset leaves it out. The caller's folder is never written, and the layer workspace reads the changes in that form.
- **A seed under the overlay** (`World::overlay`'s seeds, `--seed IMAGE PATH`, after `--overlay`): the world sees the seed's carboy image at the overlay's target and `PATH`, as a lower layer under the seed's folder in the upper folder, which takes the guest's writes there; the image is a shared image after the disks', mapped once, and takes none. The runner makes the folders on the way to the seed's folder, and checks before each pack and each write of changes that none of them became a link or a file.
- **Each command as one belljar run** of its program, found in the image as a shell finds it and started at its path, a `#!` script by its interpreter: its environment is `HOME=/root` and `PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`, then the network's, then its own, a later value of a name replacing an earlier one; it starts in its folder; its standard output and error are the runner's pipes. The image needs no shell. A variable whose name is empty or holds `=`, or that holds a zero byte, is not started (`NotStarted::Other`).
- **The run's writes reach the host when it ends:** under a read-write grant into the grant's folder, elsewhere into the root folder. A caller passes a clone of the image as the root, never the image. A write under a read-only grant or a disk is refused in the run with `EROFS`, as under a folder mounted read-only.
- **The host's edits at each command:** before each command, a turn, the runner refreshes the image with carboy's refresh against it, a walk of the root and the grants that reads no unchanged file. When nothing changed the image stays; when anything did, a host's edit or the last run's write, the new image holds only what changed and keeps the rest in the line's base, the image packed whole at the start (or whenever carboy writes the line whole again), and the world maps both (belljar's `World::base`). The scratch folder keeps only the image and its base. So a command sees the root and the grants as the host has them when it starts, its image does not change while it runs, and a turn costs in proportion to what changed. A command kept for clones gets an image packed whole, since a clone's runner maps one image.
- **The output while the command runs:** the runner sends each piece as the command writes it, to the command's sink, and the outcome keeps up to `OUTPUT_LIMIT` bytes of each stream.
- **A time limit or an interruption** ends the connection; the runner cancels the run, which leaves no layer, so nothing it wrote reaches a folder; the outcome has the output that came before.
- **A command kept for clones** (`Guest::keep`, [ADR nm3g](../../docs/adr/2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)) runs with no layer by default, its standard error with its output, until it reads its standard input; belljar keeps the world in the runner's scratch folder as `kept-N.state`, beside a link `kept-N.img` to the image it saw. Each clone (`Guest::start_clone`) is a runner of its own, started with `--clone`, which runs the clone with the host's input: its output is both streams together, and its runner's peak is its memory. Workers parked in guest futex waits or sleeps resume independently in each clone. A command with a busy sibling when it waits is `tier_unsupported` with `clones`.
- For writable attempts, use `Session::keep_writable` or `Guest::keep_writable`. Each clone inherits the files at the wait and writes to its own layer. Swarm receipts and adopted forks report changes under `/work` since the command started. Direct callers get the same list with `CloneRun::wait_with_changes`. The host drops the files after reading the list. The session, host folders and other clones stay unchanged.
- **The relay and the host ports at the loopback,** through belljar's boundary port: a connection to `127.0.0.1` at the proxy port goes to the relay's socket, and one at a granted port to that port's socket; any other is refused (`ECONNREFUSED`, `ENETUNREACH`, or `ENOENT` for a Unix path). A command gets the proxy variables of `guest_network_env`, and the relay's certificate is in its trust bundle. A world with neither makes no socket.
- **A command on a terminal** (`Guest::terminal`) runs on a pseudo-terminal of the runner's (`terminal::Pty`), of the size asked, given to the world as its three standard streams; what it shows comes back as standard output. The host's keys are written to it, except the interrupt and quit keys while it sends signals, which go to the world as belljar's `Interrupt` and `Quit`; a resize sets its size and sends `WindowChanged`. A program that computes without system calls takes the interrupt at its next call.
- **No network device.** The world's `memory_mib` is belljar's memory ceiling, and a command past it ends with `SIGKILL`; its `cpus` are the processors a command is told of.
- **The world's own footprint:** after each run the runner sends the most memory the world held at once (belljar's `Outcome::peak_memory`), and `stop` gives the largest over the guest's commands as `Usage::world_peak_memory`, apart from the runner's peaks.
- **A FIFO or a socket node** made in the world works there as on Linux, and a command on a terminal is told its name, `/dev/pts/0`, as `tty` prints it.

## Errors

| Code | When |
|---|---|
| `tier_unsupported` | A program that makes a system call belljar does not answer (`TierFeature::SystemCall`, with its number); a command kept with a busy sibling (`Clones`) |
| `workspace_too_large` | `boot` found that the overlay's lower folder shows the guest more than the 16 GiB an image holds (what `Unseen` does not hide), before any runner starts. The error names the biggest top-level entries |
| `sandbox_unavailable` | The runner is not there, or no folder could be made for the guest |
| `sandbox_unsupported` | The runner exited with `EXIT_NO_PLATFORM`: belljar runs on macOS on Apple silicon. On Windows `boot` says so without a runner |
| `guest_lost` | The runner ended for another reason, did not answer in time, the connection broke, or belljar failed a run (the detail says how) |
| `runner_refused` | The runner ended with its usage exit code. The detail has its last words |
| `runner_mismatch` | The runner exited with `EXIT_PROTOCOL` and stated its protocol number |

## Setting up

Build the host and runner together for protocol 13. The guest remembers the
file identity returned by each successful keep. Only the trusted host sends
that identity to the clone runner. Belljar checks the file again if the
identity changes or the host has no record for the path. Keep the scratch
directory private throughout the session. File identity assumes a trusted
writer and provides no authentication. Receipt contents stay unchanged.

- **belljar's build** needs the sentry's target and `ld.lld` on macOS: `rustup target add aarch64-unknown-none-softfloat` and `brew install lld`. On other systems belljar builds a platform that runs no world.
- **On macOS the runner must be signed** with `hypervisor.entitlements`, or the system refuses the hypervisor: `codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements PATH`. The tests do it on a copy.

## Tests

The machine contract of [`ampoule-testkit`](../ampoule-testkit/README.md) runs against real belljar guests, all of its cases but the one ADR nbn5 names, with cases of the tier's own (a read-only grant, writes seen by a later command, the host's edits seen by the next command, an unknown system call, a swarm of clones of a kept command, a clone stopped by its interrupted flag, and a session's forks: the one adopted for its predicted call answers with its connections refused and no write, the one missed gives nothing). They are ignored by default, because they need macOS on Apple silicon, the entitlement, and a userland pack's carboy image as the world's root, named by `AMPOULE_TEST_ROOT_IMAGE`:

```sh
AMPOULE_TEST_ROOT_IMAGE=~/.chrysopoet/ampoule/toolchains/<digest>/pack.img cargo test -p ampoule-belljar --test machine -- --ignored
```

The refusals, the runner's exit codes, its loop, its refresh before each command and its keep and clone over a fake platform, and the decoder of its answers run always.

`measurements/sandbox-sessions/turns.rs` measures what a command costs on a world with a grant of 100,000 files, with nothing changed or after a host's edit, and `measurements/sandbox-sessions/turns.toml` runs it with ledgerbook for two builds of the runner, before and after the refresh at each command. `measurements/sandbox-sessions/swarm.rs` keeps a command that fills 64 MiB and starts 1, 10 or 50 clones of it at once, or boots as many guests to run it from its start, and `measurements/sandbox-sessions/swarm.toml` runs it with ledgerbook as `ampoule-clone-swarm`. `measurements/sandbox-sessions/fork.rs` runs a read-only tool call through a session after a lead in which the call is not known: directly after the lead, or forked at its start on 1 to 9 predicted calls with one right or none, and `measurements/sandbox-sessions/fork.toml` runs it with ledgerbook as `ampoule-session-tree` ([ADR 8tu2](../../docs/adr/2026-12-16-011506-8tu2-a-session-tree-forks-of-a-session-on-predicted-calls-a-resul.md)). `measurements/sandbox-sessions/hold.rs` forks a kept tool that sleeps many times at once: a given count, as many as the machine starts, or as many as a memory budget allows, and `measurements/sandbox-sessions/hold.toml` runs it with ledgerbook as `ampoule-fork-hold` ([ADR t5dg](../../docs/adr/2026-12-16-012342-t5dg-a-fork-budget-past-the-forks-memory-or-processors-the-caller.md)).

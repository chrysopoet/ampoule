# ampoule-belljar

The belljar tier: an adapter of the machine port of [`ampoule-sandbox`](../ampoule-sandbox/README.md) whose guest runs each command in belljar's process VM, with no guest kernel ([ADR nbn5](../../docs/adr/2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). It depends on `sequester`, `ampoule-sandbox`, `ampoule-wire`, belljar (`belljar`, `belljar-hvf`) and carboy (`carboy`, `carboy-fs`, `carboy-walk`), and must not depend on any other adapter: the program that starts the runner is given by the caller.

## What it does

`BelljarMachine::new(program, runner)` is a `Machine`. `boot` refuses what the tier cannot give, then starts the runner with the caller's `Program`, as a service, and waits until it answers a ping. Use `boot_checked` of the core to get a guest that may run a command.

| Item | Is |
|---|---|
| `BelljarMachine` | The `Machine`. `with_socket_folder` and `with_boot_timeout` change where each guest's socket and scratch folder go (keep the path short: 104 bytes on macOS) and how long the runner may take to pack the world and answer |
| `ampoule-belljar-runner` | The binary that holds one guest's VM, or one clone's, and answers the host on a Unix socket until it is stopped. `--help` prints its protocol and exit codes. Its command line is `protocol::RunnerLine`: a world's (`RunnerArgs`, `--root`) or a clone's (`CloneArgs`, `--clone STATE --image IMAGE`), and starts with `--protocol N` (`protocol::PROTOCOL`); its exit codes are `protocol::EXIT_*`. With `EXIT_PROTOCOL` its standard error is its own protocol number, alone |
| `protocol` | The runner's command line, its requests beside the wire's (`Asked`: `Keep`, `Clone`, with `write_asked` and `read_asked`), and its answers (`Answer`: `Pong`, `Checked`, `Ran`, `Kept`), each one frame of the wire's form |
| `compose` | The world's image as a carboy `Source`: the root folder with each grant's folder at its guest path |
| `command` | Finding a program in the image as a shell would, and the shell line that gives a command its environment, its folder and a standard error of its own |
| `apply` | Writing a run's layer changes to the folders they belong to |
| `runner` | The runner's loops over any belljar `Platform`: a world's (`serve`) and a clone's (`serve_clone`) |

## What a guest gets

- **One carboy image of the root, the grants and the disks,** packed by the runner when it starts, in its scratch folder. A grant's folder lies at its guest path, over what the root has there. A disk (a pack, `--disk IMAGE GUEST`) is a carboy image: the runner maps it once and packs its contents at its guest path, read-only, with no folder written out; its sidecar is not read ([ADR kk9u](../../docs/adr/2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). `compose::ImageSource` reads such an image as carboy's `Source`.
- **Each command as one belljar run** of the image's `/bin/sh`, which sets the command's environment over `HOME=/root` and `PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`, changes to its folder, sends standard error to `/.ampoule-belljar-stderr` in the run's layer, and replaces itself with the program.
- **The run's writes reach the host when it ends:** under a read-write grant into the grant's folder, elsewhere into the root folder. A caller passes a clone of the image as the root, never the image. Writes under a read-only grant or a disk succeed in the run and are dropped.
- **The host's edits at each command:** before each command, a turn, the runner refreshes the image with carboy's refresh against it, a walk of the root and the grants that reads no unchanged file. When nothing changed the image stays; when anything did, a host's edit or the last run's write, the world is packed again whole, since belljar maps one image with no base. So a command sees the root and the grants as the host has them when it starts, and its image does not change while it runs.
- **The output when the run ends,** to the outcome and then to the command's sink, standard output first.
- **A time limit or an interruption** ends the connection; the runner cancels the run, which leaves no layer, so nothing it wrote reaches a folder, and the outcome has no output.
- **A command kept for clones** (`Guest::keep`, [ADR nm3g](../../docs/adr/2026-12-14-230132-nm3g-a-swarm-clones-of-a-kept-command-on-the-belljar-tier-each-it.md)) runs with no layer, its standard error with its output, until it reads its standard input; belljar keeps the world in the runner's scratch folder as `kept-N.state`, beside a link `kept-N.img` to the image it saw. Each clone (`Guest::start_clone`) is a runner of its own, started with `--clone`, which runs the clone with the host's input: its writes fail, its output is both streams together, and its runner's peak is its memory. A command with more than one thread when it waits is `tier_unsupported` with `clones`.
- **The relay and the host ports at the loopback,** through belljar's boundary port: a connection to `127.0.0.1` at the proxy port goes to the relay's socket, and one at a granted port to that port's socket; any other is refused (`ECONNREFUSED`, `ENETUNREACH`, or `ENOENT` for a Unix path). A command gets the proxy variables of `guest_network_env`, and the relay's certificate is in its trust bundle. A world with neither makes no socket.
- **No network device and no terminal,** and no ceiling on memory or processors: the world's `memory_mib` and `cpus` are not enforced.

## Errors

| Code | When |
|---|---|
| `tier_unsupported` | The world asks for what belljar cannot give (`TierFeature`: `overlay`), refused before the runner starts; a terminal; a program that makes a system call belljar does not answer (`system_call`, with its number); an image with no runnable `/bin/sh` (`shell`); a command kept with more than one thread (`clones`) |
| `sandbox_unavailable` | The runner is not there, or no folder could be made for the guest |
| `sandbox_unsupported` | The runner exited with `EXIT_NO_PLATFORM`: belljar runs on macOS on Apple silicon. On Windows `boot` says so without a runner |
| `guest_lost` | The runner ended for another reason, did not answer in time, the connection broke, or belljar failed a run (the detail says how) |
| `runner_refused` | The runner ended with its usage exit code. The detail has its last words |
| `runner_mismatch` | The runner exited with `EXIT_PROTOCOL` and stated its protocol number |

## Setting up

- **belljar's build** needs the sentry's target and `ld.lld` on macOS: `rustup target add aarch64-unknown-none-softfloat` and `brew install lld`. On other systems belljar builds a platform that runs no world.
- **On macOS the runner must be signed** with `hypervisor.entitlements`, or the system refuses the hypervisor: `codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements PATH`. The tests do it on a copy.

## Tests

The machine contract of [`ampoule-testkit`](../ampoule-testkit/README.md) runs against real belljar guests, all of its cases but the three ADR nbn5 names, with cases of the tier's own (a read-only grant, writes seen by a later command, the host's edits seen by the next command, a terminal, an unknown system call, a swarm of clones of a kept command). They are ignored by default, because they need macOS on Apple silicon, the image of [`image/`](../../image/README.md) and the entitlement:

```sh
AMPOULE_TEST_IMAGE=PATH/rootfs cargo test -p ampoule-belljar --test machine -- --ignored
```

The refusals, the runner's exit codes, its loop, its refresh before each command and its keep and clone over a fake platform, and the decoder of its answers run always.

`examples/tiers.rs` measures one guest's life on either tier through the machine port (the boot until the start checks pass, one workload, the stop and the runner's peak footprint), and `examples/tiers.toml` runs it with ledgerbook for the start, the read of 100,000 files from a read-only grant, and a cold `cargo build`; the spec's comment says how to set it up. `examples/turns.rs` measures what a command costs on a world with a grant of 100,000 files, with nothing changed or after a host's edit, and `examples/turns.toml` runs it with ledgerbook for two builds of the runner, before and after the refresh at each command. `examples/swarm.rs` keeps a command that fills 64 MiB and starts 1, 10 or 50 clones of it at once, or boots as many guests to run it from its start, and `examples/swarm.toml` runs it with ledgerbook as `ampoule-clone-swarm`.

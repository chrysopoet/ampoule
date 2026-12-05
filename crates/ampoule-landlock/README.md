# ampoule-landlock

The engine sandbox on Linux ([ADR 0018](../../docs/adr/0018-the-engine-sandbox-on-linux.md)): `Landlock` implements the core's `Confiner` port with the helper `ampoule-confine`, which confines itself with Landlock and seccomp and then becomes the engine. On other systems every start is `sandbox_unsupported`.

Depends on [`ampoule`](../ampoule/README.md) (the helper starts through the `Program` port) and [`ampoule-sandbox`](../ampoule-sandbox/README.md); on Linux also on `landlock`, `seccompiler` and `libc`. It must not depend on another adapter.

## Interface

| Item | Is |
|---|---|
| `Landlock::new(program, helper, runs)` | A confiner that starts `helper` through `program`, with each run's folder under `runs` (`~/.chrysopoet/ampoule/engine-runs`) |
| `Landlock::policy(request, run)` | What the helper is told to allow for a request |
| `helper::Policy` | The helper's command line, read (`parse`) and written (`to_args`) |
| `ampoule-confine` | `ampoule-confine [--require-abi N] [--exec PATH]... [--read PATH]... [--write PATH]... [--device PATH]... [--serves] -- PROGRAM [ARGS...]`. Exit 125 unless every restriction is in force |

## What an engine may do

| Access | Allowed |
|---|---|
| Read and execute | The engine's folder; `/usr`, `/lib`, `/lib64`, `/bin`, `/sbin` |
| Read | `/etc`, `/proc/self`, each file of the request (in place), each `read_only` folder |
| Read and write | The run's folder: `files/` (a link to each file, which `{files}` names) and `home/` (its `HOME` and `TMPDIR`) |
| Devices | `/dev/null`, `/dev/zero`, `/dev/random`, `/dev/urandom`, and the GPU's where they exist |
| TCP | No connect. Bind only with `--serves`, on any port |
| Refused by seccomp | UDP and raw sockets of the internet families, packet sockets, `io_uring_setup` |
| Scoped to the sandbox | Abstract Unix sockets, signals |

Landlock is a hard requirement at ABI 6 (Linux 6.12): an older kernel gets a refusal, never an unconfined engine.

## Tests

`tests/confinement.rs` runs on Linux with the crate's `probe` example as the engine: what it reads and writes, TCP, UDP and listening, the refusal of a helper that cannot have the Landlock it needs, and the engine contract of [`ampoule-testkit`](../ampoule-testkit/README.md). They run in the container of the cross-system check, which has Landlock.

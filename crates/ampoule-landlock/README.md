# ampoule-landlock

The native sandbox on Linux ([ADR 0015](../../docs/adr/0015-the-engine-sandbox-on-linux.md), [ADR 0018](../../docs/adr/0018-the-vm-and-the-native-sandbox.md)): `Landlock` implements the core's `Confiner` port with the helper `ampoule-confine`, which confines itself with Landlock and seccomp and then becomes the program. It withholds the GPU unless the request grants it, and a socket unless the request names one ([ADR 0040](../../docs/adr/0040-a-unix-socket-in-the-native-sandbox.md)). The program works in its run's folder, which is owner-only, as is the folder of runs. On other systems every start is `sandbox_unsupported`.

Depends on [`sequester`](https://github.com/chrysopoet/sequester)'s core, the supervisor, another product (the helper starts through the `Program` port) and [`ampoule-sandbox`](../ampoule-sandbox/README.md); on Linux also on `landlock`, `seccompiler` and `libc`. It must not depend on another adapter.

## Interface

| Item | Is |
|---|---|
| `Landlock::new(program, helper, runs, sockets)` | A confiner that starts `helper` through `program`, with each run's folder under `runs` (`~/.chrysopoet/ampoule/native-runs`) and the links to sockets in `sockets` (`~/.chrysopoet/ampoule/sockets`) |
| `Landlock::policy(request, run)` | What the helper is told to allow for a request |
| `gpu_devices()` | The GPU's devices on this machine: `/dev/dri`, `/dev/kfd` and `/dev/nvidia*`, those that exist |
| `helper::Policy` | The helper's command line, read (`parse`) and written (`to_args`) |
| `ampoule-confine` | `ampoule-confine [--require-abi N] [--exec PATH]... [--read PATH]... [--write PATH]... [--device PATH]... [--listen] [--socket] -- PROGRAM [ARGS...]`. Exit 125 unless every restriction is in force |

## What a program may do

Before a start, the program's folder is checked by the core's `check_in_place` for the user's id ([ADR 0042](../../docs/adr/0042-the-native-sandbox-runs-a-folder-in-place.md)).

| Access | Allowed |
|---|---|
| Read and execute | The program's folder; `/usr`, `/lib`, `/lib64`, `/bin`, `/sbin` |
| Read | `/etc`, `/proc/self`, each file of the request (in place), each `read_only` folder |
| Read and write | The run's folder (`0700`, the program's working folder): `files/` (a link to each file, which `{files}` names) and `home/` (its `HOME` and `TMPDIR`). A Unix socket can be made in it only with `socket`, which `{socket}` names; the caller connects through the link `sockets/<run>.sock`. Landlock grants by folder, so with `socket` a socket can be made anywhere in the run's folder |
| Devices | `/dev/null`, `/dev/zero`, `/dev/random`, `/dev/urandom`; with `gpu`, also the GPU's where they exist |
| TCP | No connect. Bind only with `listen`, on any port |
| Refused by seccomp | UDP and raw sockets of the internet families, packet sockets, `io_uring_setup` |
| Scoped to the sandbox | Abstract Unix sockets, signals |

Landlock is a hard requirement at ABI 6 (Linux 6.12): an older kernel gets a refusal, never an unconfined program.

## Tests

`tests/confinement.rs` runs on Linux with the crate's `probe` example as the program: what it reads and writes, TCP, UDP and listening, a socket made only with `socket` and the runs' folders owner-only, the GPU's devices with and without `gpu` (where the machine has one that opens; the unit test checks the grants everywhere), the refusal of a helper that cannot have the Landlock it needs, and the native contract of [`ampoule-testkit`](../ampoule-testkit/README.md). They run in the container of the cross-system check, which has Landlock.

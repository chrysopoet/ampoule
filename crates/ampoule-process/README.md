# ampoule-process

The adapter of the [`ampoule`](../ampoule/README.md) `Program` port on this machine: `System`. It starts, watches and stops programs. It depends on `ampoule` and on nothing else of ampoule, and it is the only crate with `unsafe` code ([ADR 0001](../../docs/adr/0001-ampoule-product.md)).

## What `System` does

- **No shell, no input.** The program is started directly with its arguments, with empty standard input.
- **Output goes to files, never to pipes.** A process left holding one cannot hold the caller. A streamed command writes to a named, owner-only temporary file, which ampoule reads through a handle of its own at each poll (every 5 ms) and once after the command ends, and removes ([ADR 0061](../../docs/adr/0061-standard-output-as-it-is-written.md)).
- **Every program has its own process group** (a job object on Windows). When a command ends, what it left running is stopped. A time limit, a stop or an interruption stops the whole group.
- **A stop** sends SIGTERM to the group; when its first process has ended, or after the start's grace time (5 s by default), what remains gets SIGKILL. Windows ends the job at once.
- **An interruption:** `System::new(flag)` takes a flag the caller sets on Ctrl-C. The wait ends, the group is stopped, and the call returns `Error::Interrupted`.

## Memory

| Figure | macOS | Linux | Windows |
|---|---|---|---|
| Peak resident memory of the program's own process | `wait4` | `wait4` | peak working set |
| A service's memory now | `proc_pid_rusage`: resident size and physical footprint | `/proc/<pid>/status` (`VmRSS`) | working set |
| A service's lifetime peak footprint, which counts GPU memory | `proc_pid_rusage`, read after it ends and before it is reaped | none | none |
| A stopped service's group: the sum of each process's lifetime peak, read just before the stop | footprint: `proc_listpgrppids`, then `proc_pid_rusage` | resident: `/proc/*/stat` for the group, then `VmHWM` | working set: the job's process list, then `PeakWorkingSetSize` |

The first three figures are of the program's own process only. The group's figure counts every process of the group that runs when the stop begins, and `group_unread` says how many of them could not be read ([ADR 0003](../../docs/adr/0003-the-memory-of-a-services-processes.md)). A process that ended before the stop, or left the group, is not counted.

## Test

`tests/system.rs` runs the contract of [`ampoule-testkit`](../ampoule-testkit/README.md) against `System`, then what only real processes show: process groups, memory, escalation to SIGKILL, interruption, the folder and the environment. Those run on Unix; the footprint tests on macOS only. The Windows code is built and linted, and its tests are not run.

## Not yet

- A process that leaves its group (`setsid`) is not followed.
- The file behind a service's tail grows for as long as the service writes; only what is read is bounded.

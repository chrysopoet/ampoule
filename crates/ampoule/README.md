# ampoule

The core of ampoule: the supervisor's types and ports ([ADR 0001](../../docs/adr/0001-ampoule-product.md)). It depends on nothing, and knows no system. The adapter that starts real processes is [`ampoule-process`](../ampoule-process/README.md).

## Interface

| Item | Is |
|---|---|
| `Start` | What to run: a command line with no shell, its folder, its environment (inherited unless cleared), where its output goes, and the grace time of a stop |
| `Program` | The port: `execute` runs a command to its end, with an optional time limit; `execute_streaming` does the same and hands its standard output to the caller as it is written ([ADR 0061](../../docs/adr/0061-standard-output-as-it-is-written.md)); `start` starts a service that keeps running |
| `Execution` | How a command ended: exit code, time, whether the limit was reached, standard output, the tail of standard error, peak memory |
| `Service` | A started service: `state`, `memory` (now), `tail` (of standard error), `stop`, and `pid` while it runs (`None` by default, [ADR 0047](../../docs/adr/0047-a-service-names-its-process.md)). Dropping it stops it |
| `Stopped` | What `stop` returns: the peak memory (and on macOS the peak footprint) of the service's own process, and the sum of the peaks of every process of its group, with how many could not be read ([ADR 0003](../../docs/adr/0003-the-memory-of-a-services-processes.md)) |
| `wait_ready` | Waits until the caller's `Probe` says a service is ready, the service exits, or a limit passes |
| `Error` | `NoProgram`, `NotStarted` (with a reason: `NotFound`, `NotAllowed`, `Other`), `Interrupted`, `Machine` |

A time limit or a non-zero exit is not an error: it is part of the `Execution`. A memory figure a system cannot give is `None`, never zero.

## Output

| Stream | Default | Other |
|---|---|---|
| Standard output | `Stdout::Keep`: to a file, read when a command ends, or as it is written with `execute_streaming`; a service's is discarded | `Stdout::Inherit`: to the caller's |
| Standard error | `Stderr::Inherit`: to the caller's | `Stderr::Tail`: to a file, of which the last `TAIL_BYTES` (64 KiB) are read. `Stderr::Append(path)`: to the end of the caller's file as it is written, its tail read the same way ([ADR 0048](../../docs/adr/0048-standard-error-to-the-callers-file.md)) |

## Example

```rust
use std::time::Duration;
use ampoule::{Program, Start};

fn run(program: &dyn Program) -> Result<(), ampoule::Error> {
    let execution = program.execute(&Start::new("make").arg("test"), Some(Duration::from_secs(600)))?;
    println!("exit {:?}, peak {} bytes", execution.code, execution.peak_memory);
    Ok(())
}
```

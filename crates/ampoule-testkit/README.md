# ampoule-testkit

Test support for the [`ampoule`](../ampoule/README.md) `Program` port. It depends on `ampoule` only.

## `Fake`

A `Program` that runs nothing. The program name says what it does, so a test can make it fail on demand:

| Program | As a command | As a service |
|---|---|---|
| `exit CODE [STDOUT [STDERR]]` | exits with the code | has exited with the code |
| `crash` | killed by a signal | has been killed by a signal |
| `sleep` | runs until its limit, or until interrupted | runs until stopped |
| `say STDERR` | exits 0 | runs, with the text in its tail |
| `stubborn` | as `sleep` | runs; its stop fails |
| `denied` | not allowed to start | not allowed to start |
| anything else | not found | not found |

## The contract

`contract::Subject` describes, for one `Program`, how to make each kind of program the cases need. `contract!(subject)` writes one test for each case:

```rust
ampoule_testkit::contract!(MySubject);
```

Every implementation passes the same cases, the fake and [`ampoule-process`](../ampoule-process/README.md) alike: exit code and output, the tail of standard error, a program that is not found, a time limit, a service's state, memory and stop, a service that exits, waiting until ready, and interruption.

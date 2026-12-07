---
number: 0061
title: "A command's standard output, handed to the caller as it is written"
type: piece
status: Approved
date: 2026-12-07
amends: [0001]
needs: [0001]
---
# ADR 0061: A command's standard output, handed to the caller as it is written

Approved by the owner on 2026-12-07.

## Context

`Program::execute` runs a command to its end and returns its standard output in the `Execution` ([ADR 0001](0001-ampoule-product.md)). The output goes to a file ampoule keeps, read when the command ends. When the time limit stops the command the output is empty, and when the caller interrupts it `execute` returns `Interrupted` and nothing else.

Another product runs a command that prints many results, one JSON document on each line, over a long time: a tool that loads a large model once, then runs many cases. It records each line when the line is printed, so a command that is stopped at its limit, or interrupted, keeps what it had printed. With `execute` it sees nothing until the end, and nothing at all when the command is stopped.

## Decision

- **`Program` gains `execute_streaming(start, limit, stdout)`.** It runs a command as `execute` does, with the same time limit, interruption and `Execution`. While the command runs, it hands what the command writes on standard output to `stdout`, a `&mut dyn FnMut(&[u8])`, in the order it was written, in pieces of any size. Every byte the command wrote before it ended, was stopped at its limit or was interrupted is handed before the call returns. The `Execution`'s `stdout` is empty: its bytes went to the caller.
- **It needs `Stdout::Keep`,** the default. With `Stdout::Inherit` the output goes to the caller's standard output and nothing is handed.
- **The default implementation** calls `execute` and hands its whole output once, at the end. A fake whose commands are not stopped needs nothing more. An adapter that can stop a command overrides it.
- **`ampoule-process` overrides it, and keeps the output in a file.** The command writes to a temporary file through its own handle; ampoule reads the file through a second handle at each poll of its wait (every 5 ms), and once more after the command has ended. The two handles have their own positions, so reading never moves where the command writes. The file is owner-only and removed when the call returns. A pipe was not chosen: a process left holding a pipe's end can hold the caller, which a file cannot.
- **The handed bytes come from the waiting thread.** `stdout` runs on the caller's thread, between polls; a slow `stdout` delays the next poll, and with it the check of the time limit, by its own time.
- **The `Program` contract gains two cases:** every byte of a command that ends is handed, and the bytes a command wrote before its time limit stopped it are handed. `ampoule-testkit`'s fake passes both: its `talk` program writes its first argument, then runs until its limit.

## Consequences

**Positive**
- A caller sees a long command's output while it runs, and keeps what a command wrote before it was stopped.
- The callers of `execute` are unchanged.

**Negative**
- The callback adds to the time between two polls of the wait. A caller that does slow work in it stretches the time limit by that much; it is the caller's to keep it short.
- The output is in a named file in the system's temporary folder while the command runs, readable by the same user, where the unnamed file was not reachable by name.

## Alternatives considered

- **A pipe and a reader thread.** The usual way to read a child's output as it comes. Rejected: a process that leaves the group and keeps the pipe's end open holds the reader, which the file design avoids.
- **Reading the unnamed file through the command's own handle.** The handles share one position on Unix and on Windows, so each read would move where the command writes next. Rejected.
- **A `Stdout` variant that carries a callback.** `Start` is a plain value, compared and cloned, and a callback is neither. Rejected.
- **No default implementation.** Every fake of every product would have to write it. Rejected: the default is right for a fake that never stops a command, and the contract checks the adapters that do.
- **A callback that can stop the command.** Not needed now: a caller that stops reading ignores the rest, and the time limit still holds. Left open.

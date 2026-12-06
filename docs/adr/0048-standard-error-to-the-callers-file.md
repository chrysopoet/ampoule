---
number: 0048
title: "Standard error to the caller's file: Stderr::Append and NativeRequest::stderr"
type: piece
status: Approved
date: 2026-12-06
amends: [0001, 0017, 0018]
needs: [0001, 0017, 0018, 0046]
---
# ADR 0048: Standard error to the caller's file: Stderr::Append and NativeRequest::stderr

Approved under the owner's instruction of 2026-12-06 to build the native sandbox's socket and the integration that uses it, with the AI's recommendations.

## Context

A program's standard error goes to the caller's standard error (`Stderr::Inherit`) or to a file ampoule keeps, whose last 64 KiB can be read (`Stderr::Tail`). The native sandbox always keeps it ([ADR 0017](0017-the-engine-sandbox-on-macos.md), [ADR 0018](0018-the-engine-sandbox-on-linux.md)).

A product that runs a long-lived server keeps the server's log in a file of its own, which a user reads while the server runs, to see what it loaded and why it failed. With the tail alone, the product can copy what the server wrote only when it asks, or when the server stops: the log is late, and anything beyond the last 64 KiB is lost.

## Decision

- **`Stderr` gains `Append(PathBuf)`:** the program's standard error goes to the end of the caller's file as it is written, after what the file held. A file that is not there is made owner-only (`0600`). Its last 64 KiB can be read as with `Tail`, through `Service::tail` or `Execution::stderr_tail`. `Stderr` is no longer `Copy`, since it holds a path.
- **`NativeRequest` gains `stderr: Option<PathBuf>`:** an absolute path in a folder that exists, or `None` for the file ampoule keeps. A relative path is `policy_invalid` (`BadGrantPath`), and a missing folder `policy_invalid` (`FolderMissing`).
- **Both native adapters pass it through.** ampoule opens the file and hands the descriptor to the helper, so the program writes to it without any grant of its folder: the sandbox does not widen.
- **The native contract** gains a case: a program's standard error is in the caller's file while it runs, after what the file held.

## Consequences

**Positive**
- A server's log is whole and current, in the caller's own place.

**Negative**
- The caller's file grows without a limit; keeping it in bounds is the caller's job, as it was with its own log.
- A program can write anything to the caller's file. It is the caller's own log, opened only to append.

## Alternatives considered

- **The caller copies the tail into its log at the stop.** Late, and loses what is beyond 64 KiB. Rejected.
- **A grant of the log's folder, for the program to open the file itself.** It widens the sandbox for a file the program does not need to open. Rejected.

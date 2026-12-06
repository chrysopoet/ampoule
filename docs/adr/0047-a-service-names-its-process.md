---
number: 0047
title: "A service names its process: Service::pid"
type: piece
status: Approved
date: 2026-12-06
amends: [0001]
needs: [0001, 0003, 0046]
---
# ADR 0047: A service names its process: Service::pid

Approved under the owner's instruction of 2026-12-06 to build the native sandbox's socket and the integration that uses it, with the AI's recommendations.

## Context

A `Service` ([ADR 0001](0001-ampoule-product.md)) reports its state, its memory, its standard error's tail, and stops. It does not say which process it is. Another product that starts a long-lived server through the native sandbox ([ADR 0046](0046-a-unix-socket-in-the-native-sandbox.md)) needs that, for two jobs:

- **Finding a server left behind.** When the product dies, the server it started keeps running, and holds its memory and its GPU. The product's next start must find it and stop it, so it records the process id, and checks that the process is the same one before it stops it.
- **Reading its memory through its own port**, as it does for every other process it watches.

The process adapter has the id; the trait has no way to give it.

## Decision

- **`Service` gains `fn pid(&mut self) -> Option<u32>`,** with a default body that answers `None`. The process id of the service's own process while it has not been reaped; `None` once it has ended and been reaped, and from a service with no process of the system, such as a fake.
- **`ampoule-process` answers with its child's id** while the service runs.
- **The native sandbox's services pass it on.** The helper becomes the program, so the id is the program's.
- **A default body keeps every other implementation compiling** (the testkit's fake, and fakes in other products), which answer `None`.

## Consequences

**Positive**
- A caller can record the process it started and find it again after a crash.

**Negative**
- A recorded id can be reused by the system once the process has ended. The caller checks the process is the same one (its start time, or its command line) before it acts on it; ampoule does not.

## Alternatives considered

- **Stop a service's process when its caller dies, in ampoule.** A real fix for leftovers, but it needs a different mechanism on each system (a parent-death signal on Linux, a kqueue watcher on macOS, a job object on Windows), and it does not give the id for memory readings. Left for its own ADR.
- **A required method, with no default.** Every fake in every product would have to change for a value most of them never give. Rejected.

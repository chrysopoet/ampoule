---
number: 0058
title: "A carried connection sends each write at once"
type: piece
status: Approved
date: 2026-12-07
amends: [0005, 0034, 0054]
needs: [0005, 0034, 0054]
---
# ADR 0058: A carried connection sends each write at once

Approved by the owner on 2026-12-07.

## Context

A command in the guest reaches the host's ports and sockets through two carriers. Both copy bytes as they come:

- **in the guest:** the agent's forwarder, which accepts the command's connection on a loopback port and carries it over vsock ([ADR 0005](0005-the-command-sandbox.md), [ADR 0054](0054-a-host-socket-as-a-grant.md));
- **on the host:** a port link, which connects to the granted port on `127.0.0.1` ([ADR 0034](0034-a-host-port-as-a-grant.md)).

Each carrier's TCP side had Nagle's algorithm on, which is the default. When a program writes a small message right after another, the second waits until the first is acknowledged. The guest's kernel delays an acknowledgement by about 40 ms. A program that talks in small lines, such as a request and its events, so waited about 40 ms for each message after the first.

Another product's agent loop runs in the guest and talks to its host over a granted socket in JSON lines, several per step. It measured about 125 ms per step in the VM, against 2 to 4 ms outside it. Timing a reaction's phases put the time in the steps over the link, not in the world's start or end. With each write sent at once, a step takes 2 to 4 ms in the VM as well.

## Decision

- **Every connection a carrier makes or accepts over TCP sends each write at once** (`TCP_NODELAY`): the forwarder's accepted connection in the guest, and the host side of a port link.
- **A carrier adds no delay of its own.** It copies bytes as they come, and what a program writes is sent when the program writes it. Batching small writes is the program's choice, not the carrier's.
- **A test checks the setting, not the timing.** Each carrier's test asserts that the option is off on a new connection and on after the carrier sets it. A test that measured the delay would depend on timing, which the testing principles rule out.

## Consequences

- A program in the guest talks to a granted port or socket as fast as it would on the host, within the cost of vsock.
- The agent is part of the base image, so the image has a new digest, `3d009f5996fb…`, with archive SHA-256 `38bd5f8b…`, both pinned in `image/lock`. The release that serves it is plan item 5.1.1.
- More small packets go out for a program that writes many tiny pieces. On loopback and vsock that costs nothing that matters.

## Alternatives considered

- **Leave it to each program** to set the option on its own end. That covers one direction of one program: the carrier's own side still held the program's writes back. Rejected.
- **Buffer and flush on a timer in the carrier.** It adds the delay this removes, and a timer to tune. Rejected.

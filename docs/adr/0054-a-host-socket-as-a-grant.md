---
number: 0054
title: "A host Unix socket as a grant: the guest reaches it at a loopback port"
type: piece
status: Approved
date: 2026-12-06
amends: [0034]
needs: [0034, 0037, 0046]
---
# ADR 0054: A host Unix socket as a grant: the guest reaches it at a loopback port

## Context

A policy may grant a host port ([ADR 0034](0034-a-host-port-as-a-grant.md)): `ports = ["127.0.0.1:5432"]`, and a program in the guest reaches it at its own `127.0.0.1:5432`. The guest's side is a loopback listener of the agent, carried over vsock port 65536 + PORT to a Unix socket of the run, the link; the host's side of the link connects each connection to the host's `127.0.0.1:PORT` (`ampoule-relay/src/ports.rs`).

A service that serves only on a Unix socket cannot be granted. Such a service is often the safer one: a socket in a folder only its owner can open is reachable by that user alone, where a loopback port is reachable by every process of every user on the machine. A service that another program starts for one sandbox session, and wants no one else to reach, serves on a socket for this reason. [ADR 0046](0046-a-unix-socket-in-the-native-sandbox.md) gives the native sandbox's program a socket to serve on; this is the other direction, the guest reaching a socket of the host.

## Decision

- **`sockets` in the policy:** each entry a host socket and the guest port it is reached at, `sockets = [{ path = "~/.local/run/db.sock", port = 7000 }]`. The path is absolute or under `~/`, as a grant's host path is. The port is refused as `policy_invalid` when it is 0, named twice, a port of `ports`, or the proxy port ([ADR 0037](0037-the-proxy-port-as-a-setting.md)).
- **A caller may add one in code:** `Request::sockets`, a list of `SocketGrant { path, port }`, checked by the same rules in `World::validate`. The core decides; the adapter carries.
- **The guest side does not change.** The guest's port is listened on and carried exactly as a granted port is, so a program uses `127.0.0.1:PORT` and needs no knowledge of the host's socket.
- **The host side is the egress adapter's:** `Egress::open_socket(path)` opens a link whose every connection is carried byte for byte to that socket, connected at the time of the connection. A socket that is not there, or refuses, closes the guest's connection, as a port with nothing listening does; the session goes on.
- **A path too long for the system's socket address** is refused before the guest boots with `socket_path_too_long` ([ADR 0046](0046-a-unix-socket-in-the-native-sandbox.md)), naming the grant.
- **The receipt names the sockets,** path and port, beside `ports`; its signed header moves to the next version.
- **A socket is a grant of everything that serves there,** as a port is. The policy, or the caller in code, is where it is written.

### Criteria

| Criterion | How it is checked |
|---|---|
| Bytes reach a host socket through a link and come back | The egress contract, for the fake and the relay |
| A program in the guest reaches a granted socket at `127.0.0.1:PORT`; a socket not granted is not reachable | A real-VM test with a server on a host socket |
| A socket removed and made again during a session is reached again by the next connection | A real-VM test |
| Port 0, a port twice, a port of `ports`, the proxy port, a relative path and a path too long are refused before boot | Policy tests and the property test |
| The receipt and the schema name the sockets | Snapshot tests |

Checked on 2026-12-07: the egress contract's socket case passes against the relay and the fake; the policy tests and the property test (sockets generated, valid and not) agree with the schema; a consumer test refuses each bad socket before anything is copied and finds the socket in the receipt; on a real guest, a server listening only on a host Unix socket answered at `127.0.0.1:7000`, a port without a grant did not, and the service started again on a new socket at the same path was reached by the next connection. The type is `HostSocket`, not `SocketGrant` as written above: `SocketGrant` already names the native sandbox's socket grant (ADR 0046). The receipt's signed header is `ampoule-receipt-13`.

## Consequences

**Positive**
- A service reachable by its owner only, through a socket, can be given to a guest without opening a loopback port to every user.
- A caller that starts a service for one sandbox session grants it without a port.

**Negative**
- One more kind of grant in the policy, the schema and the receipt.
- The guest still sees a loopback port: a program that wants a socket path in the guest cannot have one.

## Alternatives considered

- **A socket in the guest as well,** at a path the policy names. A program could use it as on the host, but the agent would need a second kind of listener and the start checks a second kind of mount. No program asks for it. Rejected for now.
- **The service on a loopback port.** Every local user can reach it. Rejected.
- **A `ports` entry with a path in place of `127.0.0.1:PORT`.** One field with two meanings. Rejected.

## Open questions

- None for this piece.

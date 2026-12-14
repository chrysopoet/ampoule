# ampoule-agent

The first process of an ampoule guest ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). It mounts `/proc`, `/sys`, `/dev`, `/tmp` the read-only disks `AMPOULE_DISKS` names (the guest paths, separated by commas, in the order the host attached the disks: the first is `/dev/vda`, mounted as erofs), and the host folders `AMPOULE_MOUNTS` names (`TAG=PATH:ro|rw`, separated by commas; `init::parse_mounts`), each with a read-ahead of 1 MiB, then the overlay `AMPOULE_OVERLAY` names (`TARGET:LOWER:UPPER:WORK`, guest paths; `init::parse_overlay`; ADR cz6e), removes the kernel's `dummy0` interface over netlink, then listens on vsock, answers the host's requests and runs the commands it is sent. It needs no tool of the image. A step that fails is said on standard error, and the host's start checks then refuse the guest. It depends on [`ampoule-wire`](../ampoule-wire/README.md) and must not depend on any other ampoule crate: it is built static for Linux, and the image carries it ([`image/`](../../image/README.md)).

## What it does

| Request | The agent |
|---|---|
| `Ping` | answers `Pong` |
| `Check` | reports its build (`BUILD`), the network interfaces except `lo`, and the `virtiofs` and `erofs` mounts (host folders and disks) with their read-only flag, read from `/sys/class/net` and `/proc/mounts` |
| `Run` | starts the program directly, with no shell, in a session of its own (so with no terminal) that is also its process group, with empty standard input; streams its output as it comes; then answers `Exited` with the code or the signal. A program that cannot start is `Refused`, with the reason |

- **What a command leaves running ends with it:** when the command ends, its group is killed and reaped. A process that starts its own session is outside the group, and is left to end with the guest.
- **A terminal run**: the command gets a pseudo-terminal as its controlling terminal and its three streams, in a session of its own; `Input` is written to it and `Resize` applied, until the connection ends.
- **Time limits are the host's.** The agent has none. While a command runs the host sends nothing on its connection, so the agent watches it: when the host closes it, at a time limit or an interruption, or anything arrives, the command's group is killed, and the guest goes on for the next command. The watch is woken when the command ends, so it costs a command nothing.
- **Requests on one connection are answered one at a time, in order.** A request that cannot be decoded ends the connection with its error.
- **The guest's memory goes back to the host** (`memory`): every 5 s the binary reads `/proc/meminfo`. When the file cache it could drop (`Cached` less `Shmem`) is over 128 MiB, it drops it (`drop_caches` 1: file pages only, so folders and inodes stay cached) and compacts the free memory; when the free memory grew by 64 MiB since the last look, it compacts it. The kernel reports free memory to the host only in whole blocks of 2 MiB, which compacting makes. A failure is said once on standard error, and the watch stops.
- **Host ports**: for each port in `AMPOULE_PORTS`, the binary listens on the guest's `127.0.0.1:PORT` and carries each connection to vsock port `HOST_PORT_BASE + PORT`, which the host links to the same port on its loopback.
- **The relay's guest side** (`forward`): with `AMPOULE_PROXY_PORT` set, the binary listens on `127.0.0.1` at that port (the policy's, 27631 by default) and carries each connection to the host's vsock port 6000 (`RELAY_PORT`), byte for byte. A connection the host refuses is closed for the client.
- **`serve`** is the logic, over any connection with a descriptor (watched as above) and any writer. The binary listens on vsock port `ampoule_wire::PORT` and serves each connection on a thread. The binary runs on Linux only; the logic and its tests run on any Unix.
- **`unsafe`** is only in `src/sys.rs` (signals, reaping, the command's own session, the watch of the connection, mounts, the netlink request and the vsock socket), with a comment on each block.

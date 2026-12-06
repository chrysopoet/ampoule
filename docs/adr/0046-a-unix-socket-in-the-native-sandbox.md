---
number: 0046
title: "A Unix socket in the native sandbox: a program serves on a socket and nothing else"
type: piece
status: Approved
date: 2026-12-06
amends: [0017, 0018, 0021]
needs: [0003, 0017, 0018, 0021]
---
# ADR 0046: A Unix socket in the native sandbox: a program serves on a socket and nothing else

## Context

The native sandbox lets a program serve in one way: `listen` ([ADR 0021](0021-the-vm-and-the-native-sandbox.md)), a TCP port on the loopback. Every process of every user on the machine can reach such a port. A program that serves only the user who started it, such as an inference server, is better served on a Unix socket in a folder that only that user can open: no other user can connect, and no network grant is needed. Another product that starts its server this way today cannot use the native sandbox without moving to TCP, which would weaken it.

### Field check (2026-12-06, from documentation known to the author; not searched on the web this time)

| How others do it | Good | Bad |
|---|---|---|
| **systemd socket activation, launchd sockets:** the caller binds the socket and hands the open listening descriptor to the program | The program never needs a right to make a socket; any path the caller likes | The program must accept an inherited descriptor (`LISTEN_FDS`). Most servers, llama.cpp's among them, do not |
| **Docker, bubblewrap, Flatpak:** a host folder that holds the socket is mounted into the sandbox | Plain paths | A mount; neither the App Sandbox nor Landlock has one |
| **App Sandbox apps:** a socket in the app's container or its application-group container | Works with no network entitlement | The container's path is long; group containers need a team identifier |
| **Seatbelt-based agent sandboxes:** a profile lists allowed socket paths | Any path | Seatbelt is deprecated and rejected here ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)) |

ampoule stands out by doing what none of these does at once: the socket is the program's only way in, the folder is owner-only on both systems, the caller is given a short path to it, and the run's report says whether the system could hold the program to it.

### Checked on this Mac (2026-12-06, macOS 27, a probe program under `ampoule native run`, without `--listen`)

| Check | Result |
|---|---|
| Bind and listen on a Unix socket in the container (`Data/files/s.sock`) | **Works.** The host connected and read the program's answer |
| The same with a relative path, `s.sock` | Works: the program's working folder is the container's `Data`, so it lands in `Data/s.sock` |
| The host connects through a symbolic link in a short folder outside the container | Works |
| Bind a socket in `/tmp` | Refused (`Operation not permitted`) |
| Bind a TCP port on the loopback | Refused (`Operation not permitted`) |
| The container's `Data` folder | `drwx------` (owner only) |
| Length of the socket's path in the container | 94 bytes for `Data/s.sock`, 100 for `Data/files/s.sock`, with a 16-character user name. macOS allows 103 |

These are checks, pass or fail, and a count of bytes; nothing was timed, so nothing went through ledgerbook.

Two things follow:

1. **On macOS a confined program can already serve on a socket in its container, with no grant.** As with the GPU ([ADR 0021](0021-the-vm-and-the-native-sandbox.md)), the App Sandbox cannot withhold it. It is reachable only by the user's own processes, since the container is owner-only.
2. **The container's path leaves almost no room:** a user name three characters longer than this one, or a longer socket name, would pass macOS's limit.

On Linux, read from the code: the run's folder is granted every file right, including making a socket, and the run's folders are made with `create_dir_all`, so they get the default mode (usually `0755`), not owner-only.

## Decision

### What a caller asks for

- **`NativeRequest` gains `socket: Option<String>`:** the name of a Unix socket the program may serve on. The name follows the rule of a file's name (letters, digits, `.`, `_` and `-`, not `.` or `..`) and is at most 32 bytes.
- **`socket` is independent of `listen`.** A program that serves on a socket only has `socket` and no `listen`: it gets no TCP and, on macOS, no `network.server` entitlement.
- **`{socket}` in an argument** is replaced by the path the program must bind, as `{files}` is: a path relative to the program's working folder, so its length does not depend on where the run's folder is. The adapter starts the program in the folder that holds the socket.

### What the caller gets back

- **`Confiner::start` returns the service and the socket's host path.** The path is a symbolic link in `~/.chrysopoet/ampoule/sockets/` (owner-only, `0700`), named for the run, which points at the socket in the run's folder. The caller connects to that path. The link is removed when the service stops or is dropped.
- **The host path is checked before the program starts.** If it is longer than the system allows (103 bytes on macOS, 107 on Linux), the start fails with a new error code, `socket_path_too_long`, which carries the path and the limit. It never falls back to TCP or to another place.
- **ampoule does not wait for the socket.** Whether the program is ready is the caller's check, as for a TCP port.

### Owner-only on both systems

- **macOS:** the socket is in the container's `Data` folder, which is `0700`.
- **Linux:** the run's folder, and the folder of the socket links, are made `0700`. This applies to every native run, with or without a socket: today's default mode is a weakness, fixed here.

### Enforced where the system can

- **Linux withholds it.** Without `socket`, the run's folder loses the right to make a socket (`MakeSock`); with it, only the socket's folder has it. The refusal is tested with a probe, as the other denials are.
- **macOS cannot withhold it.** The App Sandbox lets a program make a socket in its container whatever it is signed with. As for the GPU, this is documented, not hidden: the `native_run` output carries `"socket": {"granted": <bool>, "enforced": <bool>, "path": <host path or null>}`, and `enforced` is false on macOS.

### The command

`ampoule native run` gains `--socket NAME`. With it, the command prints the host path on standard error before the program starts, and puts it in the `--json` output. The `schema` command gains `socket` in the input of `native run`, the new output field and the new error code.

### Errors

- `policy_invalid` for a name that breaks the rule above.
- `socket_path_too_long` (new) when the host path passes the system's limit.

### Criteria

- **Confinement, on this Mac (opt-in tests):** a program with `socket` serves on it, and the host connects through the returned path; it cannot bind a socket outside its container, nor a TCP port without `listen`; the link is gone after the stop.
- **Confinement, on Linux (in the crosscheck container):** the same, and without `socket` a socket cannot be made even in the run's folder; the run's folders are `0700`.
- **Length:** a unit test of the check at the limit and one byte past it, on each system's limit.
- **The core:** the rules of `socket` with unit tests, and the testkit's fake `Confiner` and `native_contract!` cover the socket, passed by the fake and both adapters.
- **The consumer crate** starts a program with a socket and connects to it through the library alone.

## Consequences

**Positive**
- A program that serves only its user needs no network grant at all.
- A socket-only program has less access than with `listen`.
- Linux's run folders become owner-only for every native run.

**Negative**
- On macOS the grant is not enforced: any confined program can make a socket in its own container. The report says so.
- A symbolic link per run, in a folder of ampoule's, to keep and to clean.
- The relative path ties the program's working folder to the socket's folder, so a program that changes its working folder before it binds would miss it. `{socket}` is documented as a relative path for that reason.

## Alternatives considered

- **Move the program to TCP on the loopback.** Every user on the machine could connect. Rejected.
- **Socket activation: ampoule binds, the program inherits the descriptor.** The strongest, and no path limit inside the sandbox, but most servers do not accept a descriptor. Kept as a possible later addition for programs that do.
- **The socket at a host path the caller chooses, granted as an exception.** The App Sandbox has no way to grant a socket outside the container short of a temporary exception, which widens the helper for every run of its profile. Rejected.
- **An absolute path in the container.** No symbolic link, but 94 to 100 bytes on this Mac: a longer user name fails. Rejected.
- **No change, since macOS already allows it.** Linux would refuse it once enforced, the caller would not learn the path, and the report would not say what the program could do. Rejected.

## Open questions

- Whether `socket` should allow more than one socket. No known need.
- Windows: no native sandbox yet; AF_UNIX exists there, and the Windows ADR decides.

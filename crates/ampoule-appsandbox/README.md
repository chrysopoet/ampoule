# ampoule-appsandbox

The native sandbox on macOS ([ADR 0014](../../docs/adr/0014-the-engine-sandbox-on-macos.md), [ADR 0018](../../docs/adr/0018-the-vm-and-the-native-sandbox.md)): `AppSandbox` implements the core's `Confiner` port with a pool of App Sandbox helpers that it makes, signs ad hoc and reuses. It cannot withhold the GPU: the App Sandbox gives a program Metal whatever it is signed with, so `can_withhold_gpu` is false and `gpu` changes no entitlement. Nor a socket in the container ([ADR 0040](../../docs/adr/0040-a-unix-socket-in-the-native-sandbox.md)): `can_withhold_socket` is false, and a socket needs no entitlement, so a socket-only program gets no `network.server`. On Linux and Windows every start is `sandbox_unsupported`.

Depends on [`sequester`](https://github.com/chrysopoet/sequester)'s core, the supervisor, another product (it starts `codesign`, `cp` and the helper through the `Program` port) and [`ampoule-sandbox`](../ampoule-sandbox/README.md). It must not depend on another adapter.

## Interface

| Item | Is |
|---|---|
| `AppSandbox::new(program, cell, cells, real_home, sockets)` | A confiner whose helpers are copies of the built helper `cell`, kept under `cells` (`~/.chrysopoet/ampoule/cells`), with the links to sockets in `sockets` (`~/.chrysopoet/ampoule/sockets`) |
| `AppSandbox::with_pool_name` | Keeps a pool's identifiers and containers apart from others; the tests use `test` |
| `entitlements(request)` | The helper's entitlements: the App Sandbox, `network.server` when the program listens, and a read-only exception for the program's folder, each `read_only` folder and each file (a file alone, a folder with what is in it), by its path and its real path |
| `with_identifier(binary, identifier)` | The built helper with a container's bundle identifier in place of its placeholder |
| `ampoule-cell` | The helper: `ampoule-cell --denied HOME -- PROGRAM [ARGS...]`. It refuses to run (exit 125) unless a listing of `HOME` is refused, then becomes `PROGRAM` |

## How a start goes

1. The request is checked by the core's rules, and its program's folder and folders above it by `check_in_place` for the user's id (ADR 0042).
2. A container is taken from the pool's free list, `cells/containers/<pool>/<index>`, by locking its file: the lowest idle index, or the next one when all are busy. There is no cap and no waiting. Containers are shared by every profile, and grow only with the programs running at once ([ADR 0043](../../docs/adr/0043-containers-from-a-free-list.md)).
3. The helper of the request's profile in that container, `cells/<profile>/<index>/`, is made once: the built helper with the container's identifier `org.chrysopoet.ampoule.cell.<pool>.<index>` patched into its embedded `Info.plist`, signed with the entitlements, and run once so macOS makes its container.
4. The container (`~/Library/Containers/<identifier>/Data`) is emptied, and each file is a link in its `files` folder to the caller's file. Nothing is copied: the program's folder and its files are read in place, under the read-only exceptions the helper is signed with ([ADR 0042](../../docs/adr/0042-the-native-sandbox-runs-a-folder-in-place.md)). Emptying the container removes the links, never what they point at.
5. With a socket, its link `sockets/<pool>.<index>.sock` is made to `<container>/<name>`, checked against the length limit first.
6. The helper starts in the container, with the program, `{files}` and `{socket}` in its arguments replaced, an environment of `PATH` only, and its standard error kept as a tail. Stopping or dropping the service empties the container and frees it for the next program.

## Tests

The unit tests check the patching, the entitlements and the identifiers. `tests/confinement.rs` checks, on this Mac, that a program reads its files and nothing else, cannot make a socket outside its container, cannot write outside its container or connect out, reads a `read_only` folder and cannot write it, cannot write its own folder or write through the link of a file, which survives the run, refuses a folder another user can write before any helper is made, listens on the loopback only when it may, that a pool keeps four containers and empties them between runs, that a helper without the App Sandbox refuses to run, and the native contract of [`ampoule-testkit`](../ampoule-testkit/README.md). They make helpers whose containers stay, so they are ignored by default:

```sh
cargo test -p ampoule-appsandbox --test confinement -- --ignored --test-threads 1
```

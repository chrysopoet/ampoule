# ampoule-krun

The machine adapter of [`ampoule-sandbox`](../ampoule-sandbox/README.md) on libkrun ([ADR 0002](../../docs/adr/0002-the-sandbox-mechanism.md), [ADR 0003](../../docs/adr/0003-the-command-sandbox.md)). It depends on `ampoule`, `ampoule-sandbox` and `ampoule-wire`, and must not depend on any other adapter: the program that starts the runner is given by the caller.

## What it does

`KrunMachine::new(program, runner)` is a `Machine`. `boot` starts the runner with the caller's `Program`, as a service, and waits until the agent in the guest answers a ping. The guest is its own process group: stopping the service ends the VM, and its memory is the VM's. Use `boot_checked` of the core to get a guest that may run a command.

| Item | Is |
|---|---|
| `KrunMachine` | The `Machine`. `with_socket_folder` and `with_boot_timeout` change where the sockets go (keep the path short: 104 bytes on macOS) and how long a boot may take |
| `ampoule-krun-runner` | The binary that starts one VM and does not return while it runs. `--help` prints its protocol and exit codes. Its command line is `runner::RunnerArgs`, and starts with `--protocol N` (`runner::PROTOCOL`); its exit codes are `runner::EXIT_*`. With `EXIT_PROTOCOL` its standard error is its own protocol number, alone ([ADR 0057](../../docs/adr/0057-a-runner-that-refuses-or-does-not-match.md)) |
| `runner` | `RunnerArgs`, the command line the host builds and the runner parses |
| `sys` | The calls into libkrun, loaded with `dlopen` when the runner starts, so the crate builds without it |

## What the guest gets

- **The image folder as its root,** shared over virtio-fs. The guest writes to its root, so a caller passes a clone of the image, never the image.
- **Each grant as a virtio-fs share,** read-only enforced by the host as well as the guest.
- **Each disk of the world** (`--disk IMAGE GUEST`, [ADR 0037](../../docs/adr/0037-toolchain-packs-as-read-only-disks.md)) as a read-only block device, a raw image only, attached in the order given, so the guest sees them as `/dev/vda`, `/dev/vdb` and so on (its root is a virtio-fs folder, not a disk). The runner sets `AMPOULE_DISKS` to their guest paths, in that order, and the agent mounts each as erofs, read-only.
- **Freed memory goes back to the host.** On macOS the runner sets libkrun's free page reporting to replace mode, so the pages the guest reports free through its balloon device are swapped for fresh ones, which macOS takes back; in libkrun's default mode a world holds the most it ever touched until it ends. On Linux, libkrun's documentation says the default mode gives them back already; this was not measured here ([ADR 0070](../../docs/adr/0070-a-world-gives-back-the-memory-its-guest-frees.md)).
- **Each page of guest memory is charged once.** macOS charges a page twice while both the guest and the VMM have it mapped, as after a virtio-fs write; the patched libkrun drops the VMM's own mappings every 2 s, so the runner's `phys_footprint` is the memory the world holds ([ADR 0071](../../docs/adr/0071-a-world-is-charged-once-for-its-guests-memory.md)).
- **No network device.** The implicit vsock device that passes the guest's sockets to the host is off. The vsock ports are the agent's (5000, reached at a Unix socket the runner makes) and, with a relay, the relay's (6000, which the guest connects to and libkrun passes to the relay's Unix socket).
- **With a relay,** the runner sets `AMPOULE_PROXY_PORT` to the world's proxy port (`--proxy-port`, [ADR 0033](../../docs/adr/0033-the-proxy-port-as-a-setting.md)) and `HTTP_PROXY`/`http_proxy` (and the HTTPS ones) for the agent and its commands, so their HTTP clients go through the agent's loopback port to the relay.
- **A world's `trust`** (the relay's authority, ADR 0017) is added to `/etc/ssl/certs/ca-certificates.crt` of the world's root before it boots. The root is the run's own clone of the image.

## Errors

| Code | When |
|---|---|
| `sandbox_unavailable` | The runner is not there, or it ended because libkrun cannot be loaded. The detail says which |
| `guest_lost` | The runner ended for another reason, or the agent did not answer, or the connection broke under a command |
| `runner_refused` | The runner ended with its usage exit code: it did not accept the command line, most likely because it is not the runner this library was built with. The detail has its last words |
| `runner_mismatch` | The runner exited with `EXIT_PROTOCOL` and stated its protocol number: `sent` is the library's, `found` the runner's |
| `start_check_failed` | From `boot_checked`, not from here: the guest has an interface, a mount no grant allows, or another agent build |
| `policy_invalid` | From `boot_checked`, not from here: the world is not valid |
| `sandbox_unsupported` | This system has no libkrun backend (Windows): `boot` always says so |

## Setting up

- **libkrun** is looked for at the file `AMPOULE_LIBKRUN` names. On macOS ampoule loads only its pinned build (`sys::PINNED_BUILD`, `~/.chrysopoet/ampoule/libkrun/<build>/libkrun.dylib`): libkrun's release with the patches in [`libkrun/`](../../libkrun/lock): one lists the overlay's whiteouts with their type ([ADR 0056](../../docs/adr/0056-a-world-without-a-copy.md)), a second serves a read-only share without open and release ([ADR 0059](../../docs/adr/0059-a-read-only-share-is-read-without-open.md)), a third has it refuse extended attributes ([ADR 0060](../../docs/adr/0060-a-read-only-share-refuses-extended-attributes.md)), a fourth keeps the last files it read open ([ADR 0061](../../docs/adr/0061-the-file-server-keeps-the-files-it-read-recently-open.md)), a fifth reports a read-only share's files as the host has them ([ADR 0062](../../docs/adr/0062-a-read-only-share-reports-the-host-mode-and-owner.md)), a sixth lets the guest keep its folders' listings ([ADR 0063](../../docs/adr/0063-a-read-only-share-lets-the-guest-cache-its-folders.md)), a seventh refuses flush on it ([ADR 0064](../../docs/adr/0064-a-read-only-share-refuses-flush.md)), an eighth has the VMM drop its own mappings of guest memory every 2 s, so macOS charges each page once ([ADR 0071](../../docs/adr/0071-a-world-is-charged-once-for-its-guests-memory.md)). `libkrun/build` makes it, and installs it only when the tests of libkrun's macOS VMM code, the patches' among them, pass. On Linux it is looked for in the usual places. On macOS the runner is also told to look for libkrunfw in `/opt/homebrew/lib`. Where the libraries are found for a distributed build is decided with the distribution.
- **On macOS the runner must be signed** with `hypervisor.entitlements`, or the system refuses the hypervisor: `codesign -s - -f --entitlements crates/ampoule-krun/hypervisor.entitlements PATH`. The tests do it on a copy. Signing for distribution is not decided.

## Tests

The machine contract of [`ampoule-testkit`](../ampoule-testkit/README.md) runs against real microVMs, with a few cases of its own (no network device, a guest lost under a command, a working directory). They are ignored by default, because they need libkrun, the image of [`image/`](../../image/README.md) and the entitlement:

```sh
AMPOULE_TEST_IMAGE=PATH/rootfs cargo test -p ampoule-krun --test machine -- --ignored
```

`examples/boot.rs` measures one guest's life (the boot until its agent answers, the start checks, `true`, the stop) and prints it as one ledgerbook run, so `ledgerbook run -- target/release/examples/boot RUNNER IMAGE` records it ([ADR 0011](../../docs/adr/0011-the-command-sandbox-against-its-criteria.md)).

The time limit and the interruption of a command are enforced by a watch on the connection: when either passes, the connection is ended, the output so far is returned, and the guest is stopped by its run.

The end-to-end test in that file boots a guest with a relay, sends an allowed request with a placeholder (the stand-in sees the real value) and a refused one (the stand-in is never contacted). The tests that need none of those (the runner's command line, a missing runner, a missing libkrun, an invalid world) run always.

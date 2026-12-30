+++
id = "chrysopoet/ampoule/34ff"
area = "interfaces"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/p34v"]

[[claim]]
id = "c1"
text = "A program from a read-only grant runs in the guest and writes only to the workspace"
check = "test crates/ampoule-cli/tests/cli.rs::a_program_from_a_read_only_grant_runs_in_the_guest_and_writes_only_to_the_workspace"

[[claim]]
id = "c2"
text = "Messages arrive whole and in order, both ways"
check = "test crates/ampoule-channel/tests/channel.rs::messages_arrive_whole_and_in_order_both_ways"

[[claim]]
id = "c3"
text = "A message over the limit is refused on send, and the channel goes on"
check = "test crates/ampoule-channel/tests/channel.rs::a_message_over_the_limit_is_refused_on_send_and_the_channel_goes_on"

[[claim]]
id = "c4"
text = "A cancel wakes a waiting receive"
check = "test crates/ampoule-channel/tests/channel.rs::a_cancel_wakes_a_waiting_receive_and_the_peer_is_told"

[[claim]]
id = "c5"
text = "Senders on many threads never interleave"
check = "test crates/ampoule-channel/tests/channel.rs::senders_on_many_threads_never_interleave_and_each_keeps_its_order"

[[claim]]
id = "c6"
text = "Each message is one write of its whole frame"
check = "test crates/ampoule-channel/tests/channel.rs::each_message_is_one_write_of_its_whole_frame"

[[claim]]
id = "c7"
text = "A plan for another architecture is unavailable, and nothing runs"
check = "test crates/ampoule-install/tests/install.rs::a_plan_for_another_architecture_is_unavailable_and_nothing_runs"

[[claim]]
id = "c8"
text = "A program that writes a file gives it back to the folder"
check = "test crates/ampoule-install/tests/install.rs::a_program_that_writes_a_file_gives_it_back_to_the_folder"

[[claim]]
id = "c9"
text = "A host the plan does not allow is refused"
check = "test crates/ampoule-install/tests/install.rs::a_host_the_plan_does_not_allow_is_refused"

[[claim]]
id = "c10"
text = "A failing program gives its exit code and applies nothing"
check = "test crates/ampoule-install/tests/install.rs::a_failing_program_gives_its_exit_code_and_applies_nothing"

[[claim]]
id = "c11"
text = "An install leaves no workspace behind, whether it passes or fails"
check = "test crates/ampoule-install/tests/install.rs::an_install_leaves_no_workspace_behind_whether_it_passes_or_fails"

[[claim]]
id = "c12"
text = "An install that cannot start leaves no workspace behind"
check = "test crates/ampoule-install/tests/install.rs::an_install_that_cannot_start_leaves_no_workspace_behind"

[[claim]]
id = "c13"
text = "Each of potion's plans reaches its own hosts and no other"
check = "test crates/ampoule-install/tests/network.rs::each_potion_plan_reaches_its_own_hosts_and_no_other"

[[claim]]
id = "c14"
text = "A plan that names a pattern or no host name is unavailable"
check = "test crates/ampoule-install/tests/network.rs::a_plan_that_names_a_pattern_or_no_host_name_is_unavailable"

[[claim]]
id = "c15"
text = "Names that differ only in case come back when the folder tells them apart"
check = "test crates/ampoule-install/tests/install.rs::names_that_differ_only_in_case_come_back_when_the_folder_tells_them_apart"

[[claim]]
id = "c16"
text = "A folder whose neighbour ignores case while it does not is unavailable"
check = "test crates/ampoule-install/tests/install.rs::a_folder_whose_neighbour_ignores_case_while_it_does_not_is_unavailable"

[[claim]]
id = "c17"
text = "potion's userland and Python packs install in the VM with every name"
check = "test crates/ampoule-install/tests/install.rs::potions_userland_and_python_packs_install_in_the_vm_with_every_name"

[[claim]]
id = "c18"
text = "A failed install's standard error reaches the caller as data"
check = "test crates/ampoule-install/tests/install.rs::a_failing_programs_standard_error_reaches_the_caller"
+++
# How other products use the VM sandbox

## Context

Three kinds of caller use the VM sandbox of [ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) as a component, and each needs something of it without ampoule becoming their product:

- **An agent harness** is a program that talks to a model and acts on files and commands, such as Crush, opencode or Codex CLI. A harness is a product of its own: ampoule's job is to be the best sandbox for a harness in general, not to contain one. On a host, a harness asks its user before each write, command or request, or is routed to the sandbox tool by tool, and what it forgets to route it does on the real project. In the guest every tool of the harness runs inside the boundary, whatever tools it has or gains, so a question per action adds friction and no safety.
- **A product that runs its own program in a guest,** such as an agent loop, talks to it over a host socket the session grants: the host listens on a Unix socket and the guest's program connects at `127.0.0.1:PORT`. ampoule carries the bytes and nothing more. Written by each caller, framing is a place for the same bugs: with Nagle's algorithm on at the guest's TCP end, which is the program's own and which no ampoule test shows, each small message after the first waits.
- **potion** builds packs from their installers. The installer runs in an install world: a confined world whose network reaches only the installer's hosts, and whose changes are given back to the caller. potion defines that as a port, `InstallWorld`, and depends on no sandbox. ampoule's install world is its VM sandbox, which runs a command in a VM over a folder, with its network limited to a policy's `hosts`, and gives back the changes (`Run::apply`).

## Current State

### The whole harness runs in the guest

- **ampoule has no harness.** No harness is among its packs, scripts, documents or tests. Which harness to use, how it is obtained, configured and started, and what it needs from a model server are decisions of the harness product.
- **The whole harness runs in the guest,** as any other program does. The harness's own approvals are not ampoule's concern: what leaves the world is decided by the policy before and by the changeset after.
- **ampoule provides, for any harness:**
  - to be in the guest: a read-only grant of the folder that holds it, at a guest path of the policy's choice, with no pack, and a toolchain pack from potion for a harness that needs a runtime such as Node;
  - a local model: a granted host port, reached at the guest's own `127.0.0.1`, which no proxy port clashes with;
  - a remote model: the relay to named hosts, with the key replaced by a placeholder, so the key is never in the guest;
  - a place to work: a copy of the project at `/work`, and the harness's own configuration and data in the guest's `/root` and `/tmp`, which are not in the changeset;
  - review: one changeset and one signed receipt for the whole session, and a refusal and a record of a request to any host the policy does not allow.
- **What ampoule provides is tested with a generic program,** a shell script from a read-only grant: it runs in the guest with no pack, writes to `/work` and to `/tmp`, only `/work` is in the changeset, and the granted folder cannot be written. The granted port has its own real-VM test. No harness name is in the repository other than in the records of the harness products.

### A typed channel over a granted host socket

- **A crate of its own, `ampoule-channel`, that depends only on `ampoule-wire`.** A program in a guest links it with nothing of the VM sandbox; the host links the same crate. `ampoule-vm` re-exports it as `ampoule_vm::channel` and adds `Prepared::add_channel(&listener, port)`, which grants the listener's socket by the rules of `add_socket`.
- **The frame is the wire's.** `ampoule-wire` makes its frame reader and writer public, `read_frame(from, limit)` and `write_frame(to, payload, limit)`, so there is one frame parser: a 4-byte big-endian length and its bytes. A channel's payload is a kind byte and its bytes: 0 a message, 1 the end, 2 a cancel. A frame of no known kind, or an end or cancel with bytes, is `channel_malformed`.
- **One write for each frame,** its length and bytes together, so no small write waits for an acknowledgement. **A channel over TCP turns Nagle off** (`Channel::connect`, `Channel::over_tcp`), on the guest's end too.
- **Ordered, and shared safely.** `Channel` has `send`, `receive`, `end`, and `split` into a `Sender` (cloneable; a frame is written whole under a lock, so the messages of many threads never interleave) and a `Receiver`. `receive` gives `None` after the peer's end, every time.
- **A limit for each channel,** 1 MiB unless set, at most 16 MiB. A message over it is refused on send before anything is written, and the channel goes on; on receive, before anything is allocated, and the channel is broken (`channel_broken` after).
- **Cancellable.** A `Canceller`, from any thread, wakes a waiting `receive` and makes later calls on this end `channel_cancelled`. It writes a cancel frame when it can without waiting, and shuts the connection down either way, so the peer reads `channel_peer_cancelled` or `channel_cut`, never a hang. `Listener::canceller()` stops a waiting `accept`.
- **The host's end is `Listener`** (Unix only, as the VM sandbox is): it binds a socket only its owner may open (mode 0600, set right after the bind, so the caller's folder should be its own as well), and removes it when dropped. A file already at the path is not replaced.
- **Errors carry a code:** `channel_io`, `channel_too_large`, `channel_limit_invalid`, `channel_malformed`, `channel_cut`, `channel_cancelled`, `channel_peer_cancelled`, `channel_ended`, `channel_broken`, listed in `ChannelError::CODES`. No command uses the channel, so `ampoule schema` does not list them.
- **It carries bytes and holds no harness:** no request ids, no message types, no encoding of what is inside.
- **Checks:** order, ends, refusals, cancels and the listener are in `tests/channel.rs`; the frame reader has property and fuzz tests with a fixed seed ([ADR p34v](2026-12-05-114052-p34v-how-the-sandbox-is-tested.md)); a small message makes a round trip host to guest through a real guest; two small messages in a row are not held back, with the median exchange bounded at 30 ms in the opt-in real-VM consumer test; and a product uses the channel through the library alone, in `ampoule-consumer`'s real-VM test.

### The install world of potion

1. **A new adapter crate, `ampoule-install`,** implements potion's `InstallWorld` on `ampoule-vm`. It is the only crate that uses both. The command does not use it, and nothing in ampoule depends on it.
2. **A run of a plan is one VM session:**
   - the folder the caller gives is made a workspace for the run, as the command's `--init` makes one (`locate_or_create_workspace`), when it is in none. **A workspace the run made is deleted as the install ends, failed or not,** through workroom (`Locations::delete_workspace`), once the session no longer holds it, and also when the run panics. A folder already in a workspace keeps it. When the install failed, its own error is returned; when it passed and the workspace cannot be deleted, that is `Unavailable`, so a left workspace is never silent;
   - **the network reaches the plan's hosts and no other:** the policy is the default one for the host's architecture, with its `hosts` set to the plan's hosts, and no other grant, secret, socket, port or pack (`policy_for`). Each host must be one name, allowed exactly; a plan that names a pattern (`*.example.com`, `*`) or anything that is not a host name is `Unavailable` before anything is made, so a plan never widens its world. potion's plans name `packages.wolfi.dev` (the userland), `static.rust-lang.org` (Rust), `nodejs.org` (Node), `dl.google.com` (Go), and `github.com` with `release-assets.githubusercontent.com` (Python); a test checks each plan's policy with the relay's own rules: its hosts are allowed, and the other plans' hosts, a host under one of its own and any other host are refused;
   - the plan's program runs with the time limit the caller set;
   - **what the program writes is kept on the file system of the caller's folder,** in a folder made beside it for the owner only (`Prepared::place_layer_in`), not in the workspace's copies folder, and removed as the install ends. So the world tells apart names that differ only in case exactly when the caller's folder does, and potion's own check of that folder (`Store::check_folder`) is true of the world too: on macOS, potion's userland and Python packs (Linux's headers, Python's terminfo) install in the VM into a folder on a case-sensitive volume, with every name. A folder that is the root of its volume, whose neighbour ignores case while it does not, is `Unavailable` before anything runs;
   - a run that exits 0 has its changes applied to the folder; a run that did not exit 0 applies nothing.
3. **Errors are mapped to potion's identities from data, never from text:**
   - a request the policy refused (a receipt decision with `allowed` false) is `Refused`;
   - a run stopped at its time limit is `TimedOut`;
   - an exit code is `Failed { exit, stderr }`, and a signal is `Failed` with `128 + signal`. `stderr` is the end of the program's real standard error in the guest, kept by potion's `InstallError::failed` (at most 16 KiB), so a caller can say why an installer stopped without reading a log; its standard output is not kept;
   - a run that could not start, the interrupt, or a failure of the VM is `Unavailable`, with the sandbox's own message as detail;
   - the measurement example `measurements/installation/install.rs` prints a failed install's identity in its JSON `error` field (`refused`, `timed_out`, `failed` with `exit`, `unavailable`, `plan`, `store`), and the detail on standard error only.
4. **The architecture of a plan must be the host's.** A plan for another is `Unavailable`; there is no cross-architecture run.
5. **The adapter holds no pack logic.** Which hosts, which program and which version are potion's. The adapter decides only how the sandbox runs it.

## Consequences

**Positive**
- Any harness runs in the guest with no change to ampoule, and no harness's release has to be followed in ampoule.
- A product talks to its program in a guest without writing framing, without the Nagle delay on either end, and can stop a wait from another thread. There is one frame parser for the agent's messages and the channel's.
- potion packs are installed by their own installers, in a world that reaches only their hosts, with no catalog in ampoule: every toolchain pack a run mounts is built this way ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). The VM sandbox's composition is used by a second product without a second copy of its rules.

**Negative**
- ampoule does not make a harness easy to start: the user or the harness product prepares the folder, the configuration and the policy. A harness's background requests show up as a denial with a policy line to add, which is right for a host the user wants and wrong for the harness's own update check; ampoule cannot tell them apart.
- One more crate, and `ampoule-wire` has two more public functions. A guest program in another language implements the frame itself: the format is in the crate's README, and is small.
- The guest's end of the channel is built for Linux by the product: the real-VM test needs `ampoule-channel`'s example built for `aarch64-unknown-linux-musl`.
- A pack's first install needs the network and minutes; a cached pack needs neither.
- An install writes a hidden folder beside the caller's folder while it runs, so the folder's parent must be writable. A folder on the main volume of a Mac still ignores case, so a pack that needs case is refused there by potion's check, as before. The install adapter is Unix only, as the VM sandbox is.
- Recorded gap, not proven: a test helper writes a program's input, and a program that refuses before it reads closes the pipe first. The helper ignores that one broken-pipe error. No test fails without this, because the race does not reproduce on demand.
- Not verified: Linux and Windows hosts, where the channel is tested in the cross-system container with Unix sockets or built and linted only; x86-64.

## Alternatives considered

- **A harness as one of ampoule's packs.** It would tie ampoule to each harness's releases, licence and way of being run.
- **The agent on the host and each of its commands in the guest.** Safety would depend on every tool of the harness being routed into the sandbox.
- **A command that writes a harness's configuration** (`ampoule vm agent`). Configuring a harness is the harness product's job.
- **The channel in `ampoule-vm`.** A guest's program would link the VM sandbox's composition, with the machine's adapter and the relay.
- **The channel in `ampoule-wire`.** The wire is the agent's protocol with the host; the channel is a caller's, though the frame is shared.
- **tokio-util's `LengthDelimitedCodec`, or ttrpc.** An async runtime, or a protocol with requests and streams, for a channel that carries bytes. Firecracker's vsock leaves message boundaries to the application, the same gap as before.
- **JSON lines.** No limit before allocation without a reader of its own, and a message cannot hold a newline unescaped.
- **A cancel that always tells the peer,** by waiting for the frame to be written. A peer that does not read would make the cancel hang; the peer sees a cut instead.
- **The install adapter in `ampoule-vm`.** `ampoule-vm` would then depend on potion.
- **Keep what the program writes in the workspace's copies folder.** That folder is on the main volume, which ignores case on a Mac: Linux's headers lost `xt_mark.h` beside `xt_MARK.h` without a word, and Python's archive did not unpack, on 2026-12-14.
- **A case-sensitive volume that ampoule makes for each install.** The caller's folder would still be where the pack lands, and the caller already gives one that tells names apart.
- **Take a plan's hosts as the policy takes any entry,** patterns included. A plan that names `*` would reach every host, and the world's limit would be the plan's word alone.
- **Keep the workspace an install made.** Each install folder is a new temporary folder, so every install left a workspace whose folder was gone: 32 after potion's trial installs, removed by hand on 2026-12-14.
- **A VM session with no workspace.** The session's copies, disks and hold are a workspace's; a second place for them is a second set of locations for one install.
- **The command as the install world.** potion would run `ampoule vm run` and parse its text; a library uses another library, not a command's output.

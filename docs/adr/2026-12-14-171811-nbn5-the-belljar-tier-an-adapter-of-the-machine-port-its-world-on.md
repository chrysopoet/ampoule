+++
id = "chrysopoet/ampoule/nbn5"
area = "design"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/494k"]

[[claim]]
id = "c1"
text = "Every case of the machine contract passes on the belljar tier, a read-only grant that cannot be written, output reaching the sink before the command ends and a command on a terminal getting its input and its size among them"
check = "test crates/ampoule-belljar/tests/machine.rs::the_machine_contract_passes_for_the_belljar_tier"

[[claim]]
id = "c2"
text = "A write, a removal, a folder made or a rename under a read-only grant is refused in the world as a read-only file system, and never reaches the grant's folder"
check = "test crates/ampoule-belljar/tests/machine.rs::a_write_under_a_read_only_grant_is_refused_and_never_reaches_its_folder"

[[claim]]
id = "c3"
text = "A later command of a guest sees what an earlier one wrote, in a grant and in the root"
check = "test crates/ampoule-belljar/tests/machine.rs::a_later_command_sees_what_an_earlier_one_wrote"

[[claim]]
id = "c4"
text = "On a terminal, the runner's pseudo-terminal carries the command's output, a resize is a window change the world is sent, and the interrupt key an interrupt, not a byte"
check = "test crates/ampoule-belljar/tests/runner.rs::a_terminal_commands_resize_and_interrupt_key_reach_its_world_as_signals"

[[claim]]
id = "c5"
text = "A system call that belljar does not answer is tier_unsupported with its number"
check = "test crates/ampoule-belljar/tests/machine.rs::a_system_call_belljar_does_not_answer_is_named_by_its_number"

[[claim]]
id = "c6"
text = "On a real belljar guest a layer shows the caller's folder under its upper folder, reported read-write at its target, and a run's writes reach the upper folder in overlayfs's form while the caller's folder is never written"
check = "test crates/ampoule-belljar/tests/machine.rs::a_layer_shows_the_callers_folder_under_its_upper_folder_and_takes_the_writes_there"

[[claim]]
id = "c7"
text = "Each kind of change of a layer reaches the folder it belongs to, and a change under a read-only grant reaches none"
check = "test crates/ampoule-belljar/src/apply.rs::each_change_reaches_the_folder_it_belongs_to"

[[claim]]
id = "c8"
text = "The root and the grants are packed into one image at their guest paths, a grant over what the root has there"
check = "test crates/ampoule-belljar/src/compose.rs::each_grant_is_packed_at_its_guest_path_over_the_root"

[[claim]]
id = "c9"
text = "A runner that refuses its command line, speaks another protocol, or has no platform each has its own code"
check = "test crates/ampoule-belljar/tests/runner.rs::each_way_a_runner_ends_before_it_answers_has_its_own_code"

[[claim]]
id = "c10"
text = "Every answer of the runner decodes to itself, and random bytes never make its decoder panic"
check = "test crates/ampoule-belljar/tests/properties.rs::every_answer_decodes_to_itself_and_random_bytes_never_panic"

[[claim]]
id = "c11"
text = "A belljar guest boots, passes the start checks, runs true and stops at least 40 % sooner than a microVM guest"
check = "measurement ampoule-tiers total_ms belljar-start microvm-start"
bound = "{'min_gain_percent': 40}"

[[claim]]
id = "c12"
text = "A belljar guest that runs true holds a peak footprint at least 50 % below a microVM guest's"
check = "measurement ampoule-tiers peak_footprint_mib belljar-start microvm-start"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c13"
text = "A belljar guest reads 100,000 files of a read-only grant, boot and stop included, at least 50 % sooner than a microVM guest"
check = "measurement ampoule-tiers total_ms belljar-read microvm-read"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c14"
text = "A belljar guest that reads 100,000 files holds a peak footprint at least 50 % below a microVM guest's"
check = "measurement ampoule-tiers peak_footprint_mib belljar-read microvm-read"
bound = "{'min_gain_percent': 50}"

[[claim]]
id = "c15"
text = "A cold cargo build runs at least 25 % sooner in a belljar guest than in a microVM guest, the boot not included"
check = "measurement ampoule-tiers exec_ms belljar-build microvm-build"
bound = "{'min_gain_percent': 25}"

[[claim]]
id = "c16"
text = "A belljar guest that runs a cold cargo build holds a peak footprint at least 30 % below a microVM guest's"
check = "measurement ampoule-tiers peak_footprint_mib belljar-build microvm-build"
bound = "{'min_gain_percent': 30}"

[[claim]]
id = "c17"
text = "The gap: a microVM guest of the 1.1 GB build root boots sooner than a belljar guest, which packs the root first"
check = "measurement ampoule-tiers boot_ms microvm-build belljar-build"

[[claim]]
id = "c18"
text = "A command sees the host's edits to a read-only and a read-write grant made before it started, in an image carboy refreshed"
check = "test crates/ampoule-belljar/tests/machine.rs::a_turn_sees_the_hosts_edits_refreshed_by_carboy"

[[claim]]
id = "c19"
text = "The runner refreshes the image before each command: when nothing changed the image stays, and a host's edit, addition or removal in the root or a grant is in the next command's image"
check = "test crates/ampoule-belljar/tests/runner.rs::each_command_sees_the_folders_as_the_host_has_them_when_it_starts"

[[claim]]
id = "c20"
text = "On a world with a read-only grant of 100,000 files, a command after a host's edit costs less with the refreshed image over its base than with the world packed again whole, the spreads apart"
check = "command ledgerbook compare --measurement ampoule-turns --batch 20261215T105247-0148 --observation turn_ms --a before-edit --b after-edit --require-better after-edit"

[[claim]]
id = "c21"
text = "Each command pays carboy's walk of the root and the grants: a command when nothing changed costs more than with the image packed again only after a write, which walked nothing"
check = "command ledgerbook compare --measurement ampoule-turns --batch 20261214T211844-9cbc --observation turn_ms --a before-still --b after-still --require-better before-still"

[[claim]]
id = "c22"
text = "The walk's tables raise the runner's peak footprint above that of a runner that packed again only after a write"
check = "command ledgerbook compare --measurement ampoule-turns --batch 20261214T211844-9cbc --observation tree_peak_footprint --a before-still --b after-still --require-better before-still"

[[claim]]
id = "c23"
text = "On a real belljar guest a command's HTTP client reaches an allowed host through the relay with the secret in place of its placeholder, and neither a host that is not allowed nor an address past the relay answers"
check = "test crates/ampoule-belljar/tests/machine.rs::a_command_reaches_an_allowed_host_through_the_relay_and_no_other"

[[claim]]
id = "c24"
text = "On a real belljar guest a granted host port is reached at the guest's own loopback and the same port, and a port not granted is refused"
check = "test crates/ampoule-belljar/tests/machine.rs::a_granted_host_port_is_reached_at_the_guests_loopback"

[[claim]]
id = "c25"
text = "A world's relay, proxy port and host ports reach the runner's command line and read back, and a port that is not 1 to 65535 is refused"
check = "test crates/ampoule-belljar/src/protocol.rs::a_worlds_relay_and_ports_read_back_and_a_bad_port_is_refused"

[[claim]]
id = "c26"
text = "The runner starts a command at the path found in the image with its folder and its environment, a later value of a name in the first's place, refuses a name a program cannot be given, gives standard error apart, and sends output to the host while the command runs"
check = "test crates/ampoule-belljar/tests/runner.rs::the_runner_answers_each_request_of_the_host"

[[claim]]
id = "c27"
text = "A command's environment starts with HOME and PATH, a later value of a name replaces an earlier one in its place, and a name that is empty or holds = or a zero byte is refused"
check = "test crates/ampoule-belljar/src/command.rs::the_environment_starts_with_home_and_path_and_takes_the_last_value_of_a_name"

[[claim]]
id = "c28"
text = "The interrupt and quit keys send signals only while the terminal sends them, read from its controlling side, and a key set to 0 sends none"
check = "test crates/ampoule-belljar/src/terminal.rs::the_interrupt_and_quit_keys_send_signals_only_while_the_terminal_sends_them"

[[claim]]
id = "c29"
text = "A new pseudo-terminal sends signals on its usual keys, takes a size, and once raw sends none"
check = "test crates/ampoule-belljar/src/terminal.rs::a_new_terminal_sends_signals_on_its_usual_keys_and_takes_a_size"

[[claim]]
id = "c30"
text = "On a real belljar guest a command is told of its world's processors and memory, a command past the memory ends with SIGKILL, and the guest's next command runs"
check = "test crates/ampoule-belljar/tests/machine.rs::a_world_holds_its_commands_to_its_memory_and_tells_them_its_processors"

[[claim]]
id = "c31"
text = "The runner gives each world the memory, the processors and the read-only paths of its command line, and a world past its memory ends as out of memory"
check = "test crates/ampoule-belljar/tests/runner.rs::the_runner_answers_each_request_of_the_host"

[[claim]]
id = "c32"
text = "An overlay packs the lower folder under the upper one as overlayfs shows them: an upper entry hides the lower one with the guest's mode, a whiteout and an opaque folder hide what is below"
check = "test crates/ampoule-belljar/src/compose.rs::an_overlay_shows_the_lower_folder_under_the_upper_one_as_overlayfs_does"

[[claim]]
id = "c33"
text = "The runner's command line refuses an overlay given twice or without its three paths"
check = "test crates/ampoule-belljar/src/protocol.rs::a_wrong_command_line_says_what_is_wrong"

[[claim]]
id = "c34"
text = "On the same world, a command after a run that wrote costs less with the refreshed image over its base than with the world packed again whole, the spreads apart"
check = "command ledgerbook compare --measurement ampoule-turns --batch 20261215T105247-0148 --observation turn_ms --a before-write --b after-write --require-better after-write"

[[claim]]
id = "c35"
text = "A command when nothing changed costs no more with the refreshed image over its base than with the world packed whole, within 10 %"
check = "command ledgerbook compare --measurement ampoule-turns --batch 20261215T105247-0148 --observation turn_ms --a before-still --b after-still --require-not-worse after-still --tolerance 10"

[[claim]]
id = "c36"
text = "On a real belljar guest the guest's usage has the world's own peak memory, apart from the runner's"
check = "test crates/ampoule-belljar/tests/machine.rs::a_fifo_made_in_the_world_carries_bytes_and_reaches_the_root_as_a_fifo"

[[claim]]
id = "c37"
text = "A change to a large world refreshes it into an image of only what changed over the image packed whole, every file is seen, a later refresh keeps the same base, the scratch folder keeps only the image and its base, and the world's peak memory is sent before the run's end"
check = "test crates/ampoule-belljar/tests/runner.rs::a_change_is_refreshed_into_an_image_over_the_line_base"

[[claim]]
id = "c38"
text = "A FIFO and a socket node a run made reach the root folder, and under an overlay its upper folder, as nodes of their kind with their modes, and the lower folder is unchanged"
check = "test crates/ampoule-belljar/src/apply.rs::a_fifo_and_a_socket_node_reach_their_folder_as_nodes"

[[claim]]
id = "c39"
text = "On a real belljar guest a FIFO made in the world carries bytes between two of its processes and reaches the root folder as a FIFO"
check = "test crates/ampoule-belljar/tests/machine.rs::a_fifo_made_in_the_world_carries_bytes_and_reaches_the_root_as_a_fifo"

[[claim]]
id = "c40"
text = "On a real belljar guest a command on a terminal is told its terminal's name, /dev/pts/0"
check = "test crates/ampoule-belljar/tests/machine.rs::a_command_on_a_terminal_is_told_its_terminals_name"

[[claim]]
id = "c41"
text = "The relay's authority is added to a copy of the root image's trust bundle in the world's root folder, not in its place, and a bundle the folder has is kept"
check = "test crates/ampoule-belljar/src/compose.rs::the_relays_authority_is_added_to_the_root_images_bundle_not_in_its_place"
+++
# The belljar tier: an adapter of the machine port, its world one image of the root and the grants

## Context

ampoule's runner port is `Machine` and `Guest` in `ampoule-sandbox` ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): `boot` makes a guest of a `World` (a root folder, grants, disks, an overlay, a relay, host ports, memory and processors), and the guest answers `check`, runs many commands with `exec`, runs one on a `terminal`, and gives its memory at `stop`. The microVM's adapter did it with an agent in the guest, until it was removed ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)); belljar's adapter is now the only one.

belljar, another product, runs a Linux program in a process VM with no guest kernel. Read at its commit `693a9b1` on 2026-12-14, its port is `Platform::run(&World) -> Outcome`:

- **One program for each run,** given as its bytes or, read again at its commit `3368631` on 2026-12-15, as its path in the image, which belljar finds as `execve` does, a `#!` script by its interpreter. The caller gives its arguments, its environment and its working folder.
- **Its files are one carboy image,** mapped read-only, and its writes go to a carboy layer file made new for the run. Read again at its commit `8c70d02` on 2026-12-15: the image may keep its unchanged files' data in a base, the image carboy refreshed it from, which the world maps with it (`World::base`); a run may go on from an earlier run's layer over the same image (`World::resume_layer`); a world's layer holds 4 GiB of data; and a run reports the most memory its world held at once (`Outcome::peak_memory`). Read again at its commit `4641deb`: a FIFO or a socket node made with `mknodat` works in the world, a FIFO opened at its path joins a pipe of the world, and a terminal the caller gives is named `/dev/pts/0`.
- **Its standard streams are the caller's,** when it gives them: each write reaches the stream as the program makes it, and a cancelled run has given its output so far. Without them, descriptors 1 and 2 are kept together and given when the run ends.
- **A ceiling on memory, and the processors a world is told of.** Read again at its commit `3146946` on 2026-12-15: a world uses at most the memory its caller gives, which `sysinfo` and `/proc/meminfo` report, and a fault past it ends the run as out of memory; it is told of at most the processors its caller gives, and its threads are not held to that many. Read again at its commit `d33e47d` on 2026-12-15: its boundary port carries each outbound stream connection of a world to a port of the caller, which links it to a stream of the host or refuses it with an errno, and a world with no port makes no socket. A process's real-time timer (`setitimer`) is answered. Read again at its commit `a8a3f14` on 2026-12-15: a terminal the caller gives answers Linux's terminal calls on the host's, and a `Signaller` sends a terminal's interrupt, quit and window change into the world.
- **A `Cancel` ends a run from outside;** a cancelled run leaves no layer file.
- **One VM for each process,** which needs the hypervisor entitlement. It runs on macOS on Apple silicon; elsewhere the platform is `NoPlatform`.

carboy's `Source` port builds an image from any tree, `LayerView::changes` reads a layer's changes against its image, and its refresh makes the next image of a folder from the one before it, reading no file whose size and times are unchanged, and says when nothing changed. A refreshed image keeps its unchanged bytes in a base, the image before it. potion keeps a pack as a carboy image. The project's ADR db9u puts belljar behind the runner port as a tier, in a new crate `ampoule-belljar`, and has each turn see the host's edits, refreshed by carboy ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) says what a turn is).

## Current State

### Where the tier sits

- **`ampoule-belljar` is an adapter of `Machine`.** Each `Guest::exec` is one belljar run. `boot_checked`, the sessions, the workspaces and the receipt of the VM sandbox stay as they are, the machine contract applies to it, and a machine is replaced, or another added for another system, by one adapter.
- **A runner process for each guest,** `ampoule-belljar-runner`, signed with the hypervisor entitlement (`hypervisor.entitlements` beside the crate). Only one VM fits in a process, and a product that uses ampoule then needs no entitlement, as [ADR 494k](2026-12-08-145326-494k-the-vm-runner-its-errors-memory-and-workspace-walk.md) decided for the microVM's runner. It is started through sequester, so `stop` gives the runner's peak memory as `Usage`.
- **The runner's command line starts with `--protocol N`,**. Its exit codes: 2 for a command line it refuses (`runner_refused`), 5 with its own number for another protocol (`runner_mismatch`), and 3 when the system has no belljar platform (`sandbox_unsupported`).
- **The library asks with the wire's requests** (`Ping`, `Check`, `Run`) over the guest's Unix socket, and the runner gives one answer for each in a frame of its own; for a run, the exit, both streams, and whether they were cut at `OUTPUT_LIMIT`.
- **The runner maps each run's layer file** to read its changes, checked in full first, since its bytes come from the guest's side. So `ampoule-belljar` is one of the platform adapters that may hold `unsafe` code, in that one module ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)).

### The world's image

- **The root folder and each grant's folder are packed into one carboy image** at `boot`: the grant's folder at its guest path, over what the root has there, and any folder on the way made. The image is kept in the guest's own scratch folder and deleted with it.
- **`check` is answered by the runner:** its build, `ampoule-belljar <version>`, and each grant it packed as a mount with its access. It reports no network interface, since belljar gives a world no device. A runner of another build fails the start checks, as a stale agent does on the microVM.
- **A disk is its carboy image,** a pack's or a read-only grant's ([ADR m8p3](2026-12-14-202442-m8p3-read-only-disks-are-carboy-images-with-an-erofs-sidecar.md)): the runner maps it and places it at its guest path as a shared image of the world's image, its bytes left in its own image and no folder written out, and reports it to `check` as a read-only mount. Its EROFS sidecar is not read. A write under it is refused in the world, as under a read-only grant. The core gives this tier a read-only grant as a folder, never as a disk ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)).
- **A root image,** when the world has one (`--root-image`, ADR kk9u): the root folder is its upper folder, in overlayfs's form, and the image and each disk are carboy's shared images of the world's image, read in place, with the root image first. A refresh before a command lists again only the folders that lie in a host folder, since an image does not change.
- **The image is refreshed before each command, a turn.** carboy's refresh against the image walks the root and the grants and reads no file whose size, times and inode are unchanged; a file modified within carboy's two seconds before the image was last checked is read again. When nothing differs, the image stays and its check moves to the refresh's start. When anything differs, a host's edit or the last run's write, the refresh writes an image of only what changed, and keeps every unchanged file's data in the line's base: the image packed whole at the start, or whenever carboy writes the line's image whole again because its base holds more dead bytes than live ones. The world maps the image over its base, and the runner keeps only the two. A command kept for clones gets an image packed whole, since a clone's runner maps one image. So a command sees the root and the grants as the host has them when it starts, and its image does not change while it runs.

### A command

- **The program is found in the image** by the command's `PATH`, or `/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`, the usual search path of a Linux shell. A program not there is `NotStarted(NotFound)`, a file without an execute bit `NotStarted(NotAllowed)`, and a working folder not there `NotStarted(NotFound)`.
- **belljar starts the program at the path found,** a script by its interpreter, so the image needs no shell. Its environment is `HOME=/root` and the `PATH` above, then the network's, then the command's own, a later value of a name replacing an earlier one in its place; a name that is empty or holds `=`, or a zero byte in a name or a value, is `NotStarted(Other)`. It starts in the command's folder.
- **Its standard output and error are two pipes of the runner's.** The runner sends each piece the program writes to the host as an answer of its own, `Output`, before the run's end, and the host gives it to the command's sink as it comes and keeps up to the output limit of each stream in the outcome.
- **A command on a terminal runs on a pseudo-terminal of the runner's,** of the size the host asks: the world gets it as its three standard streams, and what it shows goes to the host as standard output, in `Output` frames. The host's keys are written to it, except the interrupt and quit keys while it sends signals (`ISIG`), which the runner sends to the world as belljar's signals; a resize sets its size and sends a window change.
- **A time limit or an interruption cancels the run.** The run then leaves no layer, so nothing it wrote reaches a folder; the output it wrote before is the host's already.
- **A run that belljar fails for another reason,** such as a program it cannot load, is `guest_lost` with belljar's words.

### Writes

- **Each run's changes are written to the folders they belong to** when it ends, in the order the layer gives them: under a read-write grant into the grant's folder, and elsewhere into the root folder, the world's own. A change to a grant's own folder is dropped.
- **A write under a read-only grant or a disk is refused in the world with `EROFS`,** as under a folder mounted read-only: the runner gives belljar their guest paths as paths that take no write (belljar's `World::read_only`), so the program sees the refusal, and nothing under them reaches the layer.
- **The next run sees them,** in the image refreshed before it. It starts a layer of its own: the run's writes are in the folders and in that image, so an earlier run's layer would hold them twice.
- **A FIFO or a socket node the run made** is made at its path as a node of its kind with its mode, under an overlay in its upper folder, as overlayfs keeps one. A changeset leaves it out.

### A layer's overlay

- **The world shows a layer as overlayfs shows it.** The world names an overlay of three guest paths, its target, the lower folder and the upper folder, each under a grant; the runner takes them as `--overlay TARGET LOWER UPPER` and finds their host folders under the grants. It packs at the target the lower folder under the upper one: an entry of the upper folder hides the lower one, a whiteout hides it and shows nothing, an opaque folder hides every lower entry under it, and an entry's mode is the guest's, from its attribute. The two grants that hold the folders are not packed; `check` reports them and the target, read-write, as the microVM's agent mounts them.
- **A run's changes under the target go into the upper folder, in overlayfs's form,** as a Linux kernel writes it: a removed path that the lower folder has becomes a whiteout, the folders a change lies in are copied up with the lower folder's mode, and a folder made where a path was removed, or over a lower entry that is no folder, is marked opaque. The caller's folder is never written, and the layer workspace reads and applies the changes in that form.
- **The form is one crate,** `ampoule-upper`: what each entry of an upper folder is, and its marks, read and written. The layer workspace reads it and the runner reads and writes it, so the marks are kept in one place.

### What a turn costs

Measured with ledgerbook (`measurements/sandbox-sessions/turns.rs`, `measurements/sandbox-sessions/turns.toml`, measurement `ampoule-turns`) on a world of a root folder (the guest image's, when it was measured) with a read-only grant of 100,000 files of 64 bytes, five commands of one guest each:

- **A command after a host's edit, or after a run that wrote, costs less** with the refreshed image over its base than with the world packed again whole, the spreads apart (claims c20 and c34). A command when nothing changed costs the same with both (claim c35).
- **Each command pays carboy's walk:** before the refresh at each turn, a command when nothing changed cost no walk (claim c21), and the walk's tables raise the runner's peak footprint (claim c22).

### The world's footprint

- **After each run the runner sends the most memory the world held at once,** belljar's own count, in a `Peak` answer before the run's end, and `stop` gives the largest over the guest's commands as `Usage::world_peak_memory`, apart from the runner's peaks; `vm run --json` prints it as `world_peak_memory_bytes` (claim c36). The comparison with the microVM, before its removal, kept the runner's peak footprint, since the microVM's was its whole VM's.

### The network

- **The relay and the host ports are links of belljar's boundary port.** The runner gives belljar a port when the world has a relay or a host port: a connection to the loopback at the guest's proxy port goes to the relay's Unix socket, and one to the loopback at a granted port to that port's socket. Another loopback port is refused with `ECONNREFUSED`, any other address with `ENETUNREACH`, and a Unix path with `ENOENT`. A world with neither gets no port, so its programs make no socket.
- **A command gets the network variables** (`guest_network_env` in the core): the proxy at `http://127.0.0.1:<proxy port>` for HTTP and HTTPS, and `no_proxy` for the loopback when a port is granted, before the request's own environment.
- **The relay's certificate is added to the world's trust bundle** in its root folder (`trust_in` in the core), before the image is packed: the root image's bundle is copied up into the folder first (`seed_trust_bundle`), so the certificate adds to the image's roots and does not hide them (claim c41).

### What the tier refuses

- **`tier_unsupported`, a code of the core,** with what the tier cannot give as data (`TierFeature`): a system call belljar does not answer (with its number), and a command kept for clones while a sibling is busy. Both are known only once a command runs; the tier refuses no world at `boot`.
- **The world's memory and processors are belljar's ceilings:** the runner takes `--memory-mib` and `--cpus` and gives them to each run's world. A command past the memory ends with `SIGKILL`, as Linux's out-of-memory killer ends a process, and its run leaves no change. The processors are what the command is told of (`nproc`, `sched_getaffinity`), not a hold on how many threads run at once.

### The machine contract

Every case of `ampoule-testkit`'s `machine_contract` runs for the tier, by `run_all_except` with no case left out.

### Against the microVM

ampoule's benchmarks ran for both tiers through the machine port, with ledgerbook, before the microVM's removal (measurement `ampoule-tiers`; the program went with the microVM): a guest's start, the read of 100,000 files of 64 bytes from a read-only grant, and a cold `cargo build` of a project in a root of potion's packs, each from the boot to the stop, with the runner's peak footprint.

- **The belljar tier is the faster and the smaller** on the start (at least 40 % sooner, a peak at least 50 % lower), the read (at least 50 % sooner with its boot, a peak at least 50 % lower) and the build's run (at least 25 % sooner, a peak at least 30 % lower).
- **The gap is its boot of a large root,** which it packs first: the microVM booted the build root sooner, and the build's whole guest life, boot included, was within the noise of the microVM's. The packing is in proportion to the root's bytes, so a root of a few megabytes booted sooner on belljar. A world now boots over the userland pack as a shared image, which it does not pack.

### Systems

- **On a system without a belljar platform** the runner exits 3 before it opens its socket, and `boot` is `sandbox_unsupported`. Windows has no Unix socket in the library, so there `boot` says so without starting the runner.
- **The tests that need the hypervisor and a userland pack's image as the root are opt-in,** in the local 5-minute group: `AMPOULE_TEST_ROOT_IMAGE=~/.chrysopoet/ampoule/toolchains/<digest>/pack.img cargo test -p ampoule-belljar -- --ignored`.

## Consequences

**Positive**

- A command runs with no guest kernel and no file server, through the machine port, the start checks and the session the microVM used.
- The tier's writes are carboy's changes, read from the layer's index, not from a file server.
- What belljar cannot give is named by one code and a value, never a silent difference.
- A command sees the host's edits to the root and the grants made before it started, and nothing changes under it while it runs.
- A layer, kept or not, runs on the tier, in overlayfs's form, so a copy kept before the microVM's removal still opens.

**Negative**

- A layer's lower folder is packed whole into the world's image, as a grant's folder is.
- Packing costs time at `boot`, in proportion to the bytes of the grants; the root and the packs are shared images, read in place. A turn after a change costs in proportion to what changed, and the base stays on disk beside the image.
- Each command pays carboy's walk of the root and the grants, in time and in the runner's memory, in proportion to their entries (claims c21 and c22).
- A session's writes are written to the host folders after every run.
- Standard error and standard output are not ordered against each other: each is its own pipe.
- A command past its memory ends whole, with no change of its run kept, where a Linux kernel would end one process and keep what was written before. A world's threads run on as many cores as the host gives, whatever processors it is told of.
- The interrupt key reaches a program that computes without system calls only at its next call; a time limit or the host's interruption still ends it.
- A connection goes through the runner's process for each byte; a world reaches only the relay and the granted ports, by their loopback addresses.
- The build of ampoule needs belljar's: the sentry's target (`aarch64-unknown-none-softfloat`) and `ld.lld` on macOS.
- Not verified: Linux and Windows, where only the refusal (`sandbox_unsupported`) is built and tested.

## Alternatives considered

- **Refusing a world with an overlay,** so a layer ran on the microVM alone: the solution until the runner composed the overlay. A layer kept on the microVM could not run on the belljar tier. Rejected for the overlay composed by the runner, in the form the layer workspace already read.
- **A run's changes under a layer written as a carboy layer of the workspace's own.** The layer workspace would read two forms, and a copy kept on one tier would not open on the other. Rejected for overlayfs's form.
- **Dropping a write under a read-only grant when the run ends.** The program saw its write succeed and read it back in the run, and one case of the machine contract could not run. Rejected for the refusal in the world, as Linux gives it under a read-only mount.
- **No network on the tier, and a world with a host sent to the microVM.** The solution before belljar's boundary port. Rejected now that belljar carries a connection: a world with a host would boot a guest kernel for nothing.

- **A tier beside the VM sandbox, at the sandbox's level,** with a run of its own. It would repeat the composition of the policy, the workspace, the start checks and the receipt for a second run type. Rejected for an adapter of the port.
- **belljar in the caller's process.** No runner to start, but the product that uses ampoule would need the hypervisor entitlement, and only one session could run in a process. Rejected, as for the microVM in ADR 494k.
- **The runner as an agent of the wire's protocol,** streaming `Output` and ending with `Exited`. A belljar failure, such as a system call it does not answer, has no response in the agent's protocol, nor has a kept command. Rejected for answers of the runner's own, its `Output` the same as the agent's.
- **`check` answered by the library from the world it was given.** It would check nothing: a runner of another build, or one that packed other grants, would pass. Rejected for the runner's answer.
- **Each command through the image's `/bin/sh`,** which set the environment, changed to the folder, sent standard error to a file in the run's layer and replaced itself with the program: the solution before belljar gave a first program its environment, folder and streams. It needed a shell in the image, refused a variable name a shell cannot set, and gave no output until the run ended. Rejected for belljar's own start.
- **The command's environment and folder through `env` alone.** busybox's `env` cannot change the folder, and standard error would stay mixed with the output. Rejected.
- **A layer folded into the next image** (an image of the old image and its layer) **instead of the writes reaching the folders.** The root and the read-write grants would differ from what the command wrote until the session ends, unlike the microVM, and it packs the same bytes. Rejected.
- **A pack as a read-only grant of potion's tree,** packed with the rest. A pack is kept on the machine as its carboy image, not as a tree, and an image read in place needs no tree written out. Rejected for the image's contents in the world's image.
- **The image packed again only after a run that wrote,** the solution before the refresh. A command cost no walk, but a host's edit to the root or a grant between two commands was not seen until a run of the guest wrote. Rejected for the refresh at each turn.
- **The world packed again whole after any change,** the solution while belljar mapped one image with no base. A turn after a change cost in proportion to the world, not to the change (claims c20 and c34). Rejected once belljar maps an image over its base.
- **A run that goes on from the earlier run's layer** (belljar's `World::resume_layer`), so a run's writes are not written to the folders and refreshed before the next command. The folders are the copy every caller reads between commands (the session's changes), so the writes reach them at each run's end; a layer over the old image would then hold them a second time, and a resumed run is right only while nothing but the run changed the folders, which needs a change journal for the root and each grant to know. It would save the write's refresh, less than the walk every command pays (claims c34 and c35). Not taken.
- **The change journal's hint in place of the walk** (carboy's refresh from a journal). It lists only the folders that changed, but needs a journal and its token for the root and for each grant, and a journal is a hint that falls back to the walk. Not taken while the walk costs tens of milliseconds for a world of 100,000 files (claim c21).

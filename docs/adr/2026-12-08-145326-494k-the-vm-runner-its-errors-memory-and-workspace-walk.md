+++
id = "chrysopoet/ampoule/494k"
area = "design"
needs = ["chrysopoet/ampoule/cz6e", "chrysopoet/ampoule/p34v"]

[[claim]]
id = "c1"
text = "A runner that refuses its command line is named with its exit code"
check = "test crates/ampoule-belljar/tests/runner.rs::each_way_a_runner_ends_before_it_answers_has_its_own_code"

[[claim]]
id = "c2"
text = "Every error code has an example that returns its code"
check = "test crates/ampoule-cli/src/error.rs::every_example_returns_its_row_code"

[[claim]]
id = "c3"
text = "A copy's snapshot, read with carboy's walk, finds every file and folder of a deep and wide tree once"
check = "test crates/ampoule-clone/src/snapshot.rs::every_file_and_folder_of_a_deep_and_wide_tree_is_found_once"

[[claim]]
id = "c4"
text = "Reading 100 changes of a copy of 100,000 files with carboy's walk is not slower than with ampoule's own walk, beyond the noise"
check = "command ledgerbook compare --measurement ampoule-changeset --observation changes_ms --a copy-head --b copy-work --require-not-worse copy-work"

[[claim]]
id = "c5"
text = "Reading 100 changes of a layer over 100,000 files from its upper folder costs less than carboy's line refreshed by walk and diffed"
check = "command ledgerbook compare --measurement ampoule-changeset --observation changes_ms --a layer-work --b line-diff-work --require-better layer-work"

[[claim]]
id = "c6"
text = "A copy read with carboy's walk passes the workspace contract's model of generated edits"
check = "test crates/ampoule-clone/tests/contract.rs::a_copy_read_with_carboys_walk_matches_the_model_of_generated_edits"
+++
# The VM runner, its errors and its workspace walk

## Context

The machine adapter starts each world in a runner process, `ampoule-belljar-runner`, and tells it what to do on its command line ([ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). The runner is a binary of its own, built and signed apart from the library that starts it, so a host can run a runner built from other source than itself.

- **A stale runner must not look like a lost guest.** A runner that does not know a flag the library sends exits with `EXIT_USAGE` (2). Without an error of its own, that exit would be reported as `guest_lost`, with the exit code printed as Rust Debug output.
- **A large workspace is slow to read.** A copy's workspace takes snapshots of the tree (the source and the copy when the copy is made, the copy again for its changes) and removes the copy at the end. A walk that reads each entry's metadata with a call of its own costs a call per entry, and on APFS removing files from one tree from several threads gains nothing. A layer's workspace, which the VM sandbox uses, has its changes in the folder the runner writes, so reading them never walks the project.
- **carboy reads folders,** another product that ampoule already ships under potion's store: its walk lists a folder with the system's bulk call, and its line and diff give the changeset between two images of a folder, reading no file twice (carboy ADR 3tun, read on 2026-12-14). Its line packs every file of the folder into its first image.

## Current State

### Runner refusals have their own error

- **A runner that exits with `EXIT_USAGE` before it answers is its own error,** `runner_refused`. It carries the exit code and the runner's last words as detail. A caller decides on the code `runner_refused`, never on the words.
- **The host tells the runner its protocol number first,** as `--protocol N`, the first argument of every start. The number is a constant of `ampoule-belljar`, raised by any change to the command line that an older runner would not accept.
- **A runner that gets another number exits with `EXIT_PROTOCOL` (5),** and prints the number it has. The host reports it as its own error, `runner_mismatch`, with the number it sent and the number the runner has, as fields.
- **A runner built before `--protocol` existed** does not know the flag, so it exits with 2 and is reported as `runner_refused`. Both errors say the same to a caller: the runner is not the one this library was built with. They stay two codes because only the second can name the numbers.
- **The exit code is data, not Debug text.** The message prints `2`, and `None` as "a signal".
- **Both codes are rows of the error table,** so `schema` lists them and each has an example. The runner's help names `--protocol` and its exit codes.
- **Tests use a fake runner** that refuses, reports another protocol number, or does not know the flag, so each outcome is tested without a real world.

### A workspace's changes are read where its writes are

- **A layer's changes are read from its upper folder,** where the runner writes a run's changes in overlayfs's form: a whiteout is an empty file with the guest's mode in an attribute, and a folder made again is marked opaque by another. Each entry there is compared with the caller's file. So the reading costs what the command wrote, not the size of the workspace.
- **A copy's snapshots are read with carboy's walk:** carboy's `DirSource` lists each folder with the system's bulk call (`getattrlistbulk` on macOS, a `read_dir` and one `lstat` for each entry elsewhere), one folder at a time, on one thread. A subfolder removed before it is listed is skipped; the first other error stops the walk and is returned. The snapshot is what it was: every file, link and folder with its change time, anything else left out, so the core's rule that compares them is unchanged, and the workspace contract passes on it. ampoule keeps no walk of its own.
- **carboy's line and diff are not used for a workspace.** A line refreshed by walk and diffed costs more than the layer's reading of its upper folder (claim c5), and its first image packs every file of the project, so a run's start and its disk grow with the project's bytes. A copy's starting points move path by path when a part of its changes is applied or discarded, which two images of the folder cannot hold. The figures are in the measurement `ampoule-changeset`.
- **The removal stays one thread** (the standard library's), since several gained nothing.
- **`ampoule-clone` has two measurement programs:** `measurements/workspace/workspace.rs` prints the phases of one copy as a ledgerbook run, and `measurements/workspace/changeset.rs`, with its spec beside it, the cost of reading 100 changes in 100,000 files by the copy, the layer and carboy's line.

## Consequences

**Positive**
- A stale runner is named as one, in both the error and its code, and no extra process is started: the check is the first argument of the real start. Nothing changes in sequester, which only reports the exit code as data.
- Reading a copy's changes costs no more than with a walk of ampoule's own (claim c4), and a copy starts sooner, since its two snapshots cost less. One crate fewer is kept: the walk is carboy's.
- The VM sandbox's changes cost what the command wrote, whatever the size of the project.

**Negative**
- The protocol number is kept by hand: a change to the command line that forgets to raise it is not caught as a mismatch. A test that records the rendered command line of a fixed world, as a snapshot, makes such a change show in review. Two error codes are in the interface.
- The removal of a large copy still costs time at the end of each run.
- A copy's snapshot is read on one thread. On macOS the bulk call makes that cheaper than the parallel walk it replaced (claim c4); on Linux and Windows carboy's walk reads each entry with a call of its own, on one thread, and its speed there is not measured.
- The layer's reading is ampoule's own, in `ampoule-upper`, since carboy reads no overlayfs folder; the runner writes a run's carboy changes into the upper folder in the same form (ADR nbn5).

## Alternatives considered

- **Only name the exit code, with no protocol number.** A runner that is newer than the host, or that fails for another reason with code 2, is not told apart from a stale one, and no numbers are given.
- **A separate `--version` call before each start.** One more process on the path of every guest.
- **One binary: the host runs itself in runner mode.** On macOS the host would need the hypervisor entitlement, so every product that uses ampoule would be signed with it and hold more access than it needs, and a host that forgets the start hook would start itself as a runner. It belongs with how the runner is distributed, an open question (Q1).
- **Look for the stale flag in the runner's text.** A decision is never made on another program's words.
- **A patch to the pinned libkrun that charged the microVM's guest memory once per page,** remapping each 2 MiB block of guest RAM onto itself every 2 s, since macOS charged a page the guest wrote through the file-sharing server twice: the solution while ampoule had a microVM. Rejected with the microVM ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)); a belljar world reports its own peak memory.
- **Removing the copy from several threads.** No gain.
- **A walk of ampoule's own,** with one thread per processor sharing a queue of folders, each entry read with its own call (`ampoule-walk`). A crate kept for one job that carboy's walk does as well; the copy's changes cost no less with it (claim c4). Rejected for carboy's walk.
- **A layer's changes from carboy's line and diff:** a line of the workspace's view, refreshed after each run and diffed with the image before it. It reads no overlayfs mark, so the view would have to be built by ampoule from the upper folder and the project; it walks the whole project at each refresh, and its first image packs every file. Rejected: it costs more than the upper folder's reading (claim c5).
- **A copy's changes from carboy's line and diff.** Faster to list than a snapshot, but its first image packs every file of the project, and a copy's starting points move path by path when a part is applied or discarded, which two images cannot hold. Rejected for carboy's walk under the core's rule.
- **Skipping the copy's first snapshot,** by taking the time of the copy as every entry's change time. It would change the core's changeset rule, which compares change times for equality. Rejected.

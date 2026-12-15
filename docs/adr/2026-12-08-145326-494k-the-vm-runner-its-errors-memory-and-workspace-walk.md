# ADR 494k: The VM runner, its errors, its memory and its workspace walk

## Context

The machine adapter starts each guest in a runner process, `ampoule-krun-runner`, and tells it what to do on its command line. The runner is a binary of its own, built and signed apart from the library that starts it, so a host can run a runner built from other source than itself. libkrun is pinned to a build with patches of ampoule's own ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)).

- **A stale runner must not look like a lost guest.** A runner that does not know a flag the library sends exits with `EXIT_USAGE` (2). Without an error of its own, that exit is reported as `guest_lost`, with the exit code printed as Rust Debug output; only exit code 3 (no libkrun) has its own error.
- **macOS charges guest memory twice.** `phys_footprint` is the figure Activity Monitor and `top` show, and the peak a world reports. macOS charges a page of guest memory once for the guest's mapping, and once more for the VMM's own mapping when the guest touched the page first. libkrun's devices reach guest memory through the VMM's mapping: virtio-fs writes a file with `pwritev` straight from the guest's pages, and reads into them. A build writes its whole `target` folder through the share, so the pages those writes came from, which the guest keeps in its file cache, are charged twice for as long as the guest keeps them. A copy through a buffer of the VMM's own would not help, because the copy reads the page through the same mapping. The charge belongs to the VMM's page table entries, not to the pages: replacing the VMM's mapping of a range with the same memory (`mach_vm_remap` of the range onto itself, shared, overwriting) keeps every page, what it holds and the hypervisor's mapping, and ends the charge until the VMM touches the page again.
- **A large workspace is slow to read.** A copy's workspace takes snapshots of the tree (the source and the copy when the copy is made, the copy again for its changes) and removes the copy at the end. A walk that reads each entry's metadata with a call of its own costs a call per entry, and on APFS removing files from one tree from several threads gains nothing. A layer's workspace, which the VM sandbox uses, has its changes in the folder the guest writes, so reading them never walks the project.
- **carboy reads folders,** another product that ampoule already ships under potion's store: its walk lists a folder with the system's bulk call, and its line and diff give the changeset between two images of a folder, reading no file twice (carboy ADR 3tun, read on 2026-12-14). Its line packs every file of the folder into its first image.

## Decision

### Runner refusals have their own error

- **A runner that exits with `EXIT_USAGE` before the agent answers is its own error,** `runner_refused`. It carries the exit code and the runner's last words as detail. A caller decides on the code `runner_refused`, never on the words.
- **The host tells the runner its protocol number first,** as `--protocol N`, the first argument of every start. The number is a constant of `ampoule-krun`, raised by any change to the command line that an older runner would not accept.
- **A runner that gets another number exits with `EXIT_PROTOCOL` (5),** and prints the number it has. The host reports it as its own error, `runner_mismatch`, with the number it sent and the number the runner has, as fields.
- **A runner built before `--protocol` existed** does not know the flag, so it exits with 2 and is reported as `runner_refused`. Both errors say the same to a caller: the runner is not the one this library was built with. They stay two codes because only the second can name the numbers.
- **The exit code is data, not Debug text.** The message prints `2`, and `None` as "a signal".
- **Both codes are rows of the error table,** so `schema` lists them and each has an example. The runner's help names `--protocol` and its exit codes.
- **Tests use a fake runner** that refuses, reports another protocol number, or does not know the flag, so each outcome is tested without a real microVM.

### A guest's memory is charged once per page

- **An eighth patch to the pinned libkrun** (`libkrun/guest-memory-charged-once.patch`, build `1.19.8-ampoule.8`): in the replace mode of free page reporting, which the runner sets on macOS, the VMM's worker thread remaps each 2 MiB block of guest RAM onto itself every 2 s. The pages, what they hold and the guest's mapping stay as they are; the VMM's page table entries for them go, and its next access maps the page again.
- **It runs on the thread that replaces blocks for free page reports,** under the same lock, so a remap never races a replacement and never maps an old block back. A block that cannot be remapped stays as it was, and the first failure of a sweep is logged.
- **The firmware and the shared memory regions are left alone,** as replace mode leaves them. Without replace mode nothing changes.
- **Linux is not changed.** KVM charges guest memory differently, and the patch is in the macOS code of libkrun only.
- **The runner pins the new build** (`sys::PINNED_BUILD`), so a runner with an older library refuses to start.
- **Checks:** the machine test `a_page_the_guest_wrote_through_a_share_is_charged_once` fails when a page written through a share is charged twice, and a unit test in the patch checks that a remap keeps the pages, what they hold and the guest's mapping, and ends the charge.

### A workspace's changes are read where its writes are

- **A layer's changes are read from its upper folder,** where the guest writes through the file-sharing server in overlayfs's form: a whiteout is an empty file with the guest's mode in an attribute, and a folder made again is marked opaque by another. Each entry there is compared with the caller's file. So the reading costs what the command wrote, not the size of the workspace.
- **A copy's snapshots are read with carboy's walk:** carboy's `DirSource` lists each folder with the system's bulk call (`getattrlistbulk` on macOS, a `read_dir` and one `lstat` for each entry elsewhere), one folder at a time, on one thread. A subfolder removed before it is listed is skipped; the first other error stops the walk and is returned. The snapshot is what it was: every file, link and folder with its change time, anything else left out, so the core's rule that compares them is unchanged, and the workspace contract passes on it. ampoule keeps no walk of its own.
- **carboy's line and diff are not used for a workspace.** A line refreshed by walk and diffed costs more than the layer's reading of its upper folder (claim c5), and its first image packs every file of the project, so a run's start and its disk grow with the project's bytes. A copy's starting points move path by path when a part of its changes is applied or discarded, which two images of the folder cannot hold. The figures are in the measurement `ampoule-changeset`.
- **The removal stays one thread** (the standard library's), since several gained nothing.
- **`ampoule-clone` has two measurement programs:** `examples/workspace.rs` prints the phases of one copy as a ledgerbook run, and `examples/changeset.rs`, with its spec beside it, the cost of reading 100 changes in 100,000 files by the copy, the layer and carboy's line.

## Consequences

**Positive**
- A stale runner is named as one, in both the error and its code, and no extra process is started: the check is the first argument of the real start. Nothing changes in sequester, which only reports the exit code as data.
- A world's `phys_footprint` is close to the memory it holds once the guest's I/O settles, so a build's peak falls and an idle world is charged less.
- Reading a copy's changes costs no more than with a walk of ampoule's own (claim c4), and a copy starts sooner, since its two snapshots cost less. One crate fewer is kept: the walk is carboy's, which also serves the image's digest.
- The VM sandbox's changes cost what the command wrote, whatever the size of the project.

**Negative**
- The protocol number is kept by hand: a change to the command line that forgets to raise it is not caught as a mismatch. A test that records the rendered command line of a fixed world, as a snapshot, makes such a change show in review. Two new error codes are in the interface.
- Every 2 s the worker makes one Mach call per 2 MiB block of guest RAM, under the VMM's lock, and the devices map again the pages they touch next, such as the virtqueues. Builds and writes take longer, and which step is slower was not measured.
- A build's peak is still above the guest's ceiling and the runner's own memory together. It was not broken down; the pages the devices touched since the last sweep are the likely part.
- The patch is ampoule's: libkrun upstream does not have it, and it rests on how XNU charges a page mapped by both a VM and its process. A runner built against an earlier libkrun refuses to start until it is rebuilt with this one.
- The removal of a large copy still costs time at the end of each run.
- A copy's snapshot is read on one thread. On macOS the bulk call makes that cheaper than the parallel walk it replaced (claim c4); on Linux and Windows carboy's walk reads each entry with a call of its own, on one thread, and its speed there is not measured.
- The layer's reading is ampoule's own, in `ampoule-upper`, since carboy reads no overlayfs folder; the belljar tier writes a run's carboy changes into the upper folder in the same form (ADR nbn5).

## Alternatives considered

- **Only name the exit code, with no protocol number.** A runner that is newer than the host, or that fails for another reason with code 2, is not told apart from a stale one, and no numbers are given.
- **A separate `--version` call before each start.** One more process on the path of every guest.
- **One binary: the host runs itself in runner mode.** On macOS the host would need the hypervisor entitlement, so every product that uses ampoule would be signed with it and hold more access than it needs, and a host that forgets the start hook would start itself as a runner. It belongs with how the runner is distributed, an open question (Q1).
- **Look for the stale flag in the runner's text.** A decision is never made on another program's words.
- **Report the memory the VM objects hold instead of `phys_footprint`.** Activity Monitor and `top` would still show twice the memory, and no public call gives the objects' figure.
- **Copy through a buffer in virtio-fs.** The copy reads the guest's page through the VMM's mapping, which charges it a second time.
- **Touch all guest RAM from the VMM at boot.** The whole ceiling would be charged from the start.
- **Take the VMM's access away and give it back (`mprotect`).** A device thread that touched guest memory in between would crash the VM; the remap replaces the range in one step.
- **Drop the guest's file cache more often.** It lowers the extra but does not end it, and every file read again comes from the host.
- **Remap after each device request.** A Mach call per request; a sweep every 2 s costs the same whatever the load.
- **Removing the copy from several threads.** No gain.
- **A walk of ampoule's own,** with one thread per processor sharing a queue of folders, each entry read with its own call (`ampoule-walk`). A crate kept for one job that carboy's walk does as well; the copy's changes cost no less with it (claim c4). Rejected for carboy's walk.
- **A layer's changes from carboy's line and diff:** a line of the workspace's view, refreshed after each run and diffed with the image before it. It reads no overlayfs mark, so the view would have to be built by ampoule from the upper folder and the project; it walks the whole project at each refresh, and its first image packs every file. Rejected: it costs more than the upper folder's reading (claim c5).
- **A copy's changes from carboy's line and diff.** Faster to list than a snapshot, but its first image packs every file of the project, and a copy's starting points move path by path when a part is applied or discarded, which two images cannot hold. Rejected for carboy's walk under the core's rule.
- **Skipping the copy's first snapshot,** by taking the time of the copy as every entry's change time. It would change the core's changeset rule, which compares change times for equality. Rejected.

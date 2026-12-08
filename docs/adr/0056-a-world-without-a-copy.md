---
number: 0056
title: "A world without a copy: the workspace read-only, a writable layer over it, and the changeset read from the layer"
type: piece
status: Approved
date: 2026-12-08
amends: [0002, 0046, 0055]
needs: [0002, 0013, 0022, 0038, 0045, 0046, 0054, 0055]
---
# ADR 0056: A world without a copy: the workspace read-only, a writable layer over it, and the changeset read from the layer

## Context

A world starts by cloning the workspace ([ADR 0002](0002-the-sandbox-mechanism.md), [ADR 0046](0046-a-kept-copy-applied-and-reverted-many-times.md)), and takes a snapshot of both the workspace and the clone to find what changed later ([ADR 0013](0013-a-workspace-read-by-several-threads.md)). The cost of a start is the number of entries in the workspace, not what the agent will touch.

A project's build output is the largest part of its folder, and it holds no source. The project measured here is a Rust project: its build folder holds 6,758,887 entries and everything else about 1,300 (see Measurements). A world over it had not started after 12 minutes.

**The requirement, from the owner on 2026-12-08:** the product must work on projects of this size and bigger, and with or without git. So a rule that reads ignore files cannot be the way, and neither can a list of build folders, which names some folders and misses the rest.

What the code does, read on 2026-12-08:

- A start clones the tree (`clonefile` on macOS), then takes two full snapshots, each into a map keyed by path (`ampoule-clone`, `start`).
- A read-only grant is built into a disk image for any folder that is large and holds small files ([ADR 0038](0038-read-only-grants-as-disks.md)): `give_grants` measures the folder, then writes the image. Giving the workspace that way does not remove the cost; it moves it (see Measurements).
- The guest sees a folder as a virtio-fs share served by libkrun's server, which ampoule loads and does not own ([ADR 0046](0046-a-kept-copy-applied-and-reverted-many-times.md)).

### Measurements

**The figures in this section are single runs taken by hand on 2026-12-08, before the build,** with no spread. The recorded ones are in "Measured after the build".

Machine: Apple M5 Pro, 24 GiB, macOS 27.2.1, arm64. ampoule at `c1941ab`. Guest kernel 6.12.115, the base image of `image/lock`. The tests of the no-copy start used a local build with one change: a switch that gives a read-only grant as a share without measuring the folder or building a disk image. That build was thrown away and is not committed.

**The project.** Entries counted with `find`, per top-level folder:

| Folder | Entries |
|---|---|
| Build folder (`target/`) | 6,758,887 (`find` alone: 97 s) |
| Sources, docs, tools, version control, others | 553 or fewer each, about 1,300 together |

At least 1,462,937 of the build folder's entries are in one subfolder (counted with a 20 s limit, so a lower bound).

**A start, by the way the workspace is given to the world.** One run each:

| Way | Result |
|---|---|
| Clone, then two snapshots (today) | Not started after 11 min 49 s; stopped by SIGKILL (SIGTERM was ignored). The thread was in the snapshot's map insert, at 99% of one core; memory grew from 1.4 GB to 4.6 GB |
| Read-only grant as a disk image (ADR 0038) | Not started after about 7 minutes; stopped by SIGKILL (a SIGTERM at 5 minutes was ignored). 2.6 GB of memory; 65 GB written to disk by then |
| Read-only share, no image, no clone, an overlay in the guest | **0.83 s** for the whole command (`vm run`, start to exit; 0.31 s user, 0.30 s system) |

**Reading through the share and the overlay.** The first 20,000 files of one build subfolder, 387,084,484 bytes, read in full:

| | Guest, through the share | Host |
|---|---|---|
| Read all | 3,960 ms (first), 4,990 ms (again) | 646 ms |
| Stat all | 270 ms | 77 ms |

The guest is 6 to 8 times slower than the host. The second guest read was not faster, so the guest did not cache these pages at this memory size. The host's cache state was not controlled. The current clone is also read through virtio-fs, and its speed was **not** measured.

**What the guest can do** (kernel 6.12.115, running as root):

| Check | Result |
|---|---|
| `overlay` and `virtiofs` in `/proc/filesystems` | Both present |
| Overlay, lower layer a read-only share, upper layer on tmpfs | Works. The upper layer holds the new file, the edited file copied up, and a deleted file as a whiteout (a character device 0,0). The lower layer is untouched |
| Same, upper layer on a second share given `access = "rw"` | Works, with the kernel's warning `overlayfs: upper fs does not support tmpfile` |
| What the host sees of that upper layer | A new or edited file as a normal file; a whiteout as a 0-byte file with the extended attribute `user.containers.override_stat` = `0:0:020000`; every entry has that attribute, `uid:gid:mode` in octal. The mode tells a whiteout (`020000`), a directory (`040755`) and a file (`0100644`) |
| `rm -r` of a folder that exists in the workspace, upper layer on the share | **Fails** ("Directory not empty"). Removing the folder's files and then the folder fails the same way. On tmpfs both work |
| The same failure under `redirect_dir=on`, `metacopy=on,redirect_dir=on`, `index=on`, `xino=on`, `userxattr` | All six fail |
| Loop-mounting an ext4 image file as the upper layer | Not possible with this image: busybox's `mount -o loop` is refused, and the image has no `mkfs`, `losetup` or loop applet. `/dev/loop-control` and the loop driver exist |

The likely cause of the `rm -r` failure is that the share's directory listing reports a whiteout as a regular file while a stat reports a character device, so overlayfs does not count it as a whiteout. This is a reading of the symptoms, not confirmed in the kernel or the server.

**Not measured:** a real build in the guest over the share (the cost that matters); write speed through the share; the share under a Linux host; the guest's memory limit for a layer on tmpfs.

## Decision

### The workspace is not copied

- **A world does not clone or snapshot the workspace.** The guest sees the workspace folder read-only through a direct share, never a disk image. A read-only grant is given as a share when the request says so, and the folder is not measured. Its cost is independent of the number of entries.
- **A writable layer lies over it.** The guest mounts an overlay: the workspace as the lower layer, a folder of the layer's own as the upper layer, written by the guest. What the world writes goes to the layer, and the workspace is not written during a session ([ADR 0055](0055-no-sync-and-no-forks.md) stands).
- **A kept copy is its layer.** The layer is a host folder under the kept copy's id, shared read-write with the guest. It lives between sessions and holds only what was changed ([ADR 0046](0046-a-kept-copy-applied-and-reverted-many-times.md)).
- **One way for every workspace.** A small workspace is not cloned either: two ways to do one job is the cost the project avoids. A world's start no longer depends on the workspace's size.

### The changeset is read from the layer

- **The changeset is found by reading the layer, not by comparing snapshots.** An entry of the layer is added when the workspace has no such path, and changed when it has. A whiteout is a deletion. A directory is added when the workspace has none ([ADR 0045](0045-directories-in-the-changeset.md)). The kind of an entry is read from its extended attribute, which the file-sharing server writes for the guest's file type.
- **No whole-tree snapshot is taken at open, at list or at apply.** Each costs the layer's entries and the stats of the paths it lists.
- **Ignored paths stay out of the review as before** ([ADR 0022](0022-ignored-paths-out-of-the-review.md)); they are still written to the layer, so a build keeps its output.
- **Apply, discard and revert per path** ([ADR 0054](0054-changesets-per-file-and-as-patches-or-branches.md)) are as they were, over the layer's entries.

### It needs no git and no list

- **Nothing reads ignore files or names a build folder to start a world.** A folder that is not under version control works the same.

### Criteria

| Criterion | How it is checked |
|---|---|
| A world starts over a workspace of 1,000,000 entries within a limit set from the measured start on an empty workspace (0.83 s here), and the time does not grow between 10,000 and 1,000,000 entries | Real-VM test with a generated workspace; measured with ledgerbook, with spread |
| The same holds in a folder with no version control | Same test, no `.git` |
| A file created, a file changed, a file deleted and a folder deleted in the guest are listed with the right kind, and apply writes exactly those | Consumer test; real-VM test |
| `rm -r` of a folder that exists in the workspace succeeds in the guest and lists the folder and its files as deleted | Real-VM run with the patched libkrun: `changes: 2 added, 1 changed, 5 deleted`, the folder and its three entries among them. Fails with Homebrew's libkrun |
| The workspace holds no change until apply | Consumer test |
| Listing a layer of 100 entries over a workspace of 1,000,000 does not take longer than over one of 10,000 | Real-VM test, measured with ledgerbook |
| A build in the guest over the share, against the same build over a clone, within 5 % of the clone (decided 2026-12-08; measured in Measured after the build) | Real-VM test, measured with ledgerbook |

### Answers to the open questions, from the build

Built on a branch at the owner's request (2026-12-08). Approved by the owner with this ADR; the open questions below say which are decided and which are not.

- **The folder-delete failure is libkrun's listing; ampoule pins a patched libkrun.** Read in libkrun 1.19.8 and on its main branch (`devices/src/virtio/fs/macos/passthrough.rs`): a stat reads a special file's type from `user.containers.override_stat`, but a listing passes macOS's `d_type`, a regular file; overlayfs looks for whiteouts only among entries listed as character devices, so a folder holding one is never empty. The patch makes a listing of a writable share report the attribute's type for an empty regular file; a read-only share, the workspace, pays nothing. Checked in a real VM: `rm -r` of a workspace folder through the overlay fails with Homebrew's libkrun and succeeds with the patched one. The build is `libkrun/lock` (upstream at a pinned commit, the patch by its digest) and `libkrun/build`; on macOS the runner loads that build alone, and says how to make it when it is missing. The patch is to go upstream, and the pin is dropped when a release has it.
- **A conflict is judged against the start of the session that first changed the path.** The host's creation time of an upper file is not the copy-up time: copy-up gives the file the workspace's older modification time, and macOS then moves its creation time back to it (seen on the real share). So a layer keeps, for each changed path, the start of the session in which it was first listed, recorded when the session ends; a change of the workspace at that path after that time is `workspace_changed`. A user's edit made during a session before the agent touched the path is refused too: never a missed conflict, at worst one to settle by hand. After an apply the reference is the workspace's own change time right after the write. A folder is judged by its entries, never by its time (ADR 0045).
- **A copied-up file left as it was is not a change.** A file whose bytes, size and mode are the workspace's is not listed, so a tool that only opened a file for writing changes nothing.
- **The workspace is shared live.** The guest sees the user's edits to a path until it changes that path. ADR 0055's rule of no edits during a session stays, now also because overlayfs calls a change of the lower layer during a mount undefined, though never a crash.
- **The ignore files are read from the workspace,** only those of the folders above a change.
- **The guest's image is still cloned for each run;** it is small (377 entries). The `Sandbox` takes the image's cloner apart from the workspace's.

### Measured after the build

Recorded with ledgerbook as `world-start`, from `measurements/ampoule/adr-0056/start-spec.toml` in the organisation's repository.

Batch `20261208T133816-9ff6`, 2026-12-08, on the machine above. Each run is `vm run` from its start to its exit: one command that writes one file, over a generated tree of small files. The clone is ampoule at `c1941ab`. The layer is the build of this ADR, with libkrun `1.19.8-ampoule.1`. There were 3 runs per cell after a warm-up, interleaved, and all 18 passed. Wall time is in ms, as median (min–max):

| Entries | Clone | Layer |
|---|---|---|
| 10,000 | 811 (801–877) | 310 (284–318) |
| 100,000 | 5,624 (5,622–6,273) | 246 (235–249) |
| 1,000,000 | 73,753 (63,603–84,567) | 258 (244–258) |

The spreads do not overlap in any row (`ledgerbook compare`). The layer's start does not grow with the workspace. The clone's grows with it, by about 74 ms per thousand entries.

**Read speed and a real build (2026-12-08, after the figures above).** Recorded with ledgerbook: `layer-read` (batch `20261208T144158-379f`) and `layer-build` (batch `20261208T145549-4f89`), specs in `measurements/ampoule/adr-0056/`.

Read: every file of a generated tree of 100,000 files of 64 bytes, read in the guest with `find | xargs cat`. The time is read inside the guest from `/proc/uptime` (10 ms). Median (min–max), three runs each:

| Cell | Read |
|---|---|
| host | 3,237 ms (3,222–3,247) |
| layer (main) | 17,760 ms (17,720–18,050) |
| layer, 8 GiB guest | 17,850 ms |
| clone (`c1941ab`) | 22,850 ms (22,760–22,860) |
| DAX window, no `dax` mount (control) | 16,870 ms (16,710–16,940) |
| DAX window, `dax=always` mount | 16,940 ms (16,780–17,060) |

The DAX cell's mount reported DAX in every run, so DAX was active; it made no difference for small files. More guest memory made none. Permission semantics 2 (`LinuxSimplifiedFixedOwner`) could not be tried: libkrun 1.19.8 refuses the share with `EINVAL`, because that mode needs an owner set through a call its C API does not have. The server's cache policy is set in newer libkrun's Rust builder only, so it was not tried.

Real project, a Rust workspace of 55 members and 505 packages (batch `20261208T154202-f4e1`, specs in `measurements/ampoule/adr-0056/`): a cold `cargo build --workspace --offline --locked` of that workspace in the guest with 16 GiB and 14 vCPU, vendored sources and the sibling repositories it names by path as read-only grants. Median (min–max), three runs each, all passed: layer 18,810 ms (18,760–19,420), clone 18,910 ms (18,770–18,990). `ledgerbook compare`: difference of medians 100 ms, within the noise. With 8 GiB the link of its largest binary was killed by the OOM killer, so the guest needs 16 GiB for this workspace.

Build: a generated crate with the 350 registry dependencies of ampoule's lock, `cargo build --offline --locked` from cold in the guest, 8 GiB and 14 vCPU, the vendored sources a read-only grant at `/vendor` in both cells. Median (min–max), three runs each, all passed: layer 17,140 ms (16,930–19,740), clone 17,070 ms (16,840–17,390). `ledgerbook compare`: difference of medians −70 ms, within the noise. The project is a stand-in, not ampoule's own source, and the cells differ in binary and image.

## Consequences

**Positive**
- A start costs the same on any workspace: 0.83 s measured on one with 6.76 million entries, against more than 12 minutes.
- No git, no ignore file and no list of folders is needed, and no build folder is missed.
- A kept copy is small: only what was changed.
- The clone, the two snapshots and the threads that read them ([ADR 0013](0013-a-workspace-read-by-several-threads.md)) leave the start path.

**Negative**
- Reads in the guest are about 5.5 times slower than on the host for many small files (17.8 s against 3.2 s for 100,000 files). None of the settings reachable here removes it (DAX, guest memory). A real build over the layer is as fast as over the clone, since a build is mostly compiling (see Measured after the build).
- Deleting a folder that exists in the workspace failed over a share with libkrun as released. ampoule now loads only its own build of libkrun, with a patch that lists whiteouts with their type (`libkrun/`). It is to be offered upstream.
- A conflict check without a start snapshot is weaker (see Open questions).
- The layer's contents are a file-sharing server's encoding of the guest's file types. A change of that encoding in libkrun breaks the reading of the changeset. A test of the real encoding runs with the real VM tests.
- The kept-copy interface changes (no clone, a layer): a caller built on ADR 0046's clone breaks. Breaking is allowed before ampoule is public (chrysopoet/0006).
- **A defect found on the way, and its fix:** SIGTERM sets the interrupt flag, as Ctrl-C does, but the disk-image writer (`DiskWriter::write`) did not check it, so `ampoule vm run` finished a disk-image write before it stopped. Decided by the owner (2026-12-08): the port takes a cancel, which the writer checks between entries, and it returns interrupted and removes the partial image (contract tests cover it). A start that waits on a long phase must stop on SIGTERM.

## Alternatives considered

- **Leave out what the project's ignore files name.** Rejected: it needs git or a `.gitignore`, and misses a large folder that is not named in one. The owner's requirement is to work without git.
- **Leave out folders by marker or by toolchain (`CACHEDIR.TAG`, `target`, `node_modules`).** Rejected as the fix: it covers the folders it names and no others, and a clone of the rest still costs its entries. It could still be added later to shrink a layer's review.
- **A faster snapshot** (parallel, sorted bulk build in place of the map insert). Not tried. It keeps the cost proportional to the entries, and a world over 6.76 million entries would need two snapshots of 13.5 million.
- **A read-only disk image of the workspace** ([ADR 0038](0038-read-only-grants-as-disks.md)). Rejected on the measurement: not started after about 7 minutes and 65 GB written.
- **A limit on the number of entries, failing at once.** Rejected as the answer: it tells the user the project is too big, and the requirement is that it works. It may still guard another phase.
- **The layer on tmpfs in the guest.** Works, with `rm -r` correct (measured). Rejected: a layer lives in guest memory, so a build writing gigabytes cannot fit, and the changes are lost when the guest ends. The guest's memory limit was not measured.
- **Keep the clone below a size and use the layer above it.** Rejected: two ways to do one job, and a threshold that is a setting no user should have to choose.
- **Our own file-sharing server that does copy-on-write.** Not tried: libkrun's server is not ours, and writing one is a product of its own.

## Open questions

- **Deleting a folder over a share fails. Decided by the owner (2026-12-08): keep the patched libkrun** (see Answers to the open questions). The other ways seen, not taken:
  - **Fix the server's directory listing** so that a whiteout is listed as a character device. It lives in libkrun, not in ampoule; a report or a patch upstream, and a pinned fix until then. Recommended to look at first, since it keeps the layer readable on the host.
  - **A writable block device as the layer** (libkrun's `add_disk` without read-only, an ext4 image made on the host). It avoids the problem, but the host cannot read an ext4 image on macOS, so the changeset would be read through a guest, and a world would have to start to list or apply. The image has no loop support, which a block device does not need.
  - **Accept the limit** and say so: `rm -r` of an existing folder fails. Rejected by the criteria above unless the owner decides otherwise.
- **How a conflict is found without a start snapshot.** Open, by the owner's choice (2026-12-08): to be analysed in a separate ADR. ADR 0054 refuses a path the workspace changed since the copy was made. With no snapshot, the workspace's state at the guest's first write is not known. Options: record the workspace's stat of each path when it first appears in the layer (needs the guest's help), compare at list and at apply only (catches a change between those two), or rely on ADR 0055's scope of no edits during a session and say so. The owner decides.
- **Is the read speed acceptable?** Decided by the owner (2026-12-08): keep the layer as it is, with no prefetch and no disk image of the workspace. Revisit if a read-heavy workload appears. Small-file reads through the share stay about 5.5 times slower than the host; the real-workspace build and the generated build (both under Measured after the build) show no slowdown against the clone. The options measured and not taken: parallel readers (about 2.2 times faster with four), an erofs image of the read-only lower (about 5.5 times faster end to end for 100,000 files, written on every start), and a libkrun patch (the profile caps its gain near the metadata share).
- **A Linux host.** Decided by the owner (2026-12-08): deferred to the Linux steps of the plan, as chrysopoet/0006 requires. Until then it is not verified: whether the file-sharing server there writes the same attribute or a real character device, and whether it needs a privilege.
- **A glossary term.** Decided by the owner (2026-12-08) with the approval of this ADR: the writable layer is added to the glossary, and *world* and *kept copy* no longer say "a clone of the workspace".
- **Status.** Approved by the owner (2026-12-08).

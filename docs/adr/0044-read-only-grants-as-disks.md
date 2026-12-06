---
number: 0044
title: "Read-only grants as disks"
type: piece
status: Approved
date: 2026-12-06
amends: [0005]
needs: [0005, 0009, 0015, 0019, 0043]
---
# ADR 0044: Read-only grants as disks

## Context

A grant in the policy is a folder of the host that the guest sees ([ADR 0009](0009-the-sandbox-command.md)), and in the VM sandbox every grant is a virtio-fs share ([ADR 0005](0005-the-command-sandbox.md)). [ADR 0043](0043-toolchain-packs-as-read-only-disks.md) measured that a read-only folder of many files is slow over virtio-fs, and fast as a read-only disk. It left open whether the same holds for a grant.

Measured (2026-12-06, this Mac, aarch64, recorded with ledgerbook; specs in `measurements/adr-0042/`):

| Task, read-only folder | Over virtio-fs | As an erofs disk | Image written in |
|---|---|---|---|
| The vendored crates of ADR 0014's spike 1: 14,138 files, 314 MB (`sandbox-task-tune`, five runs after a warm-up, 14 vCPU, 8 GiB) | 21.9 s (20.5–22.0) | 16.0 s (15.9–16.1) | 0.2 s |
| One file of 2 GiB, read once (`sandbox-read-big`, five runs for the grant and ten for the disk, 4 vCPU, 2 GiB) | 0.80 s (0.77–0.81) | 0.76 s (0.73–0.78) | 2.1 s |

- **Many small files:** the disk is 5.9 s (27%) faster, and its image costs 0.2 s. With the crates as a disk the task runs faster than in Docker with gcc (18.6 s, [ADR 0043](0043-toolchain-packs-as-read-only-disks.md)).
- **One large file:** the two are within the noise, the file being cached by the host, and the image costs 2.1 s for nothing. A disk for such a folder is a loss.
- **The saving is in file operations, and the cost is in bytes.** From these two points, about 0.4 ms is saved for each file the guest touches, and about 1 s is spent for each GiB written. They break even at an average file of about 0.4 MB. Two points are not a rule, so the criteria below ask for a third.
- **Tuning virtio-fs did not help.** libkrun can give a share a DAX window; ampoule passes none. With a window of 1 GiB the same grant took 20.8 s, as without one (20.8 s; `sandbox-task-dax`, five runs each, the spreads overlap).
- **Writing the image in the run.** The image writer is [ADR 0043](0043-toolchain-packs-as-read-only-disks.md)'s: the library of `rust-fs-erofs` behind a port, which writes the same bytes for the same tree and leaves out special files.

## Decision

### Which grants

- **A read-write grant, and the workspace, stay virtio-fs.** The guest writes to them, and the host reads what it wrote (the changeset, [ADR 0005](0005-the-command-sandbox.md)). A disk cannot do that.
- **A read-only grant is a disk when the folder is many small files,** and a share otherwise. The core decides, from the folder as it is at the start of the run, and the user sets nothing: the rule is a fixed threshold, **at least 1,000 files and an average file under 256 KiB**, until a measurement moves it. The thresholds come from two measurements and are a proposal; the third measurement of the criteria confirms or changes them before this ADR is built.
- **The policy file does not change.** `access = "ro"` is still all a person writes. The receipt says how a grant reached the guest.

### The image

- **Written at the start of the run, from the folder as it is then,** to a file in the workspace's ampoule folder, readable by its owner only, and removed when the run ends, also when it fails. The guest sees a snapshot: what the host changes in the folder during the run is not seen. A share is live; this is a difference between the two, stated here and in the README.
- **Entries:** files, folders and symlinks are kept, with their permission bits. A socket, a device or a fifo is left out, and counted in the receipt as `skipped`. A name that is not UTF-8 refuses the run with its own error, `grant_entry_unsupported` (exit 2), which names the grant, because an image that silently lacked it would be a wrong answer.
- **No cache for now.** The image is written for each run. A cache keyed by a fingerprint of the folder, as [ADR 0015](0015-the-image-check-with-a-stamp.md) keeps for the image, is added when a measurement shows that writing costs more than it saves for a folder that does not change. At 0.2 s for 314 MB it does not today.
- **Failure:** an image that cannot be written (the disk is full) is `grant_image_failed` (exit 1), and nothing runs.

### The guest

- **Attached and mounted as [ADR 0043](0043-toolchain-packs-as-read-only-disks.md) does for a pack:** the machine port gets the disk with its guest path, the runner attaches it read-only, and the agent mounts it at the grant's path, read-only.
- **The start checks refuse a guest** in which a disk grant is not mounted read-only as erofs at its path, as they refuse a share that is not a grant.

### The receipt

- **Each grant says how it was given:** `share` or `disk`. A disk grant also names the digest of its image and the writer, by name and version, so the same folder and the same writer are the same bytes. The signed header gets a new version, and backwards compatibility is not a requirement for now.

### Where the code lives

- **The rule is in `ampoule-sandbox`,** with the access rules: whether a grant is a disk is a decision, and decisions are in the core. The writer is the adapter of ADR 0043 behind its port, and the runner and agent do what the request says. The command only reads the policy.

### Criteria

| Criterion | How it is checked |
|---|---|
| **A third point for the rule:** a folder of about 10,000 files averaging about 400 KB, as a share and as a disk, the task and the image's time | `ledgerbook`, as the two above; the thresholds are set from the three |
| The vendored crates as a disk make the task at least 20% faster than as a share | `sandbox-task-tune` |
| A folder of one 2 GiB file is a share, and costs no image | Consistency test with a fake machine; `sandbox-read-big` |
| A rule test: the vendor folder is a disk, the folder of one large file is a share, a read-write grant is a share | Unit test of the core |
| The image is removed when the run ends, ends in an error, or is interrupted | Fault-injection test |
| A disk grant is read-only in the guest: a write fails; a guest with it mounted elsewhere is refused | Real-VM test; start-check test |
| A name that is not UTF-8 refuses the run with `grant_entry_unsupported` and names the grant; a socket is skipped and counted | Unit and consumer tests |
| The receipt names `share` or `disk`, and the image's digest and writer for a disk | Snapshot of the receipt |
| The image is not readable by another user | Security test on its mode |

## Consequences

**Positive**
- A read-only folder of many files costs a run 27% less on the task measured, with no setting for the user.
- The receipt for a disk grant names the digest of what the guest saw, which a share cannot.

**Negative**
- Two ways for a read-only grant to reach the guest, decided by a rule, which a person must understand when a run is slower than expected. The receipt and the README say which was used.
- A run copies the folder to an image at its start: 0.2 s for the crates, and a copy of the folder on the host's disk for the length of the run.
- A disk is a snapshot, a share is live. A program in the guest that waits for the host to change a read-only folder cannot do so with a disk.
- The thresholds rest on two measurements, until the third.

## Alternatives considered

- **Every read-only grant a disk.** Rejected: one file of 2 GiB costs 2.1 s to write and gains nothing.
- **No read-only grant a disk** (today). Rejected: 5.9 s of 21.9 s lost on the task measured.
- **A setting in the policy, `transport = "disk"`, for each grant.** Not chosen as the way: the user would have to know the rule, and a setting is for what the product cannot work out itself, which here it can, from the folder. It may be added as an override if the rule is wrong for a folder.
- **Tune virtio-fs** (a DAX window). Rejected by measurement: no change.
- **A cache of the image from the first run.** Deferred, by the rule to measure before optimizing.
- **Disk for read-write grants.** Impossible: the host must see what the guest wrote.

## Open questions

- **The thresholds,** until the third measurement.
- **A folder that grows large** (a cache of models): the rule reads the folder at the start, and walks it. The cost of the walk for a very large folder is not measured.
- **The native sandbox** ([ADR 0021](0021-the-vm-and-the-native-sandbox.md)) gives a grant as the folder itself, so a read-only grant there is live, and in the VM a snapshot. Whether that is a difference to document or to remove is for the owner.

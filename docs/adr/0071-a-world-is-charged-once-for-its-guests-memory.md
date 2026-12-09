---
number: 0071
title: "A world is charged once for each page of its guest's memory"
type: decision
status: Approved
date: 2026-12-09
amends: []
needs: [0035, 0056, 0070]
---
# ADR 0071: A world is charged once for each page of its guest's memory

Approved by the owner on 2026-12-09 ("fix About 1.3 GiB unexplained during a build … do whatever you can to fix it. i approve").

## Context

[ADR 0070](0070-a-world-gives-back-the-memory-its-guest-frees.md) left one question open: during a build the runner's `phys_footprint` peaked about 1.3 GiB above the guest's 2048 MiB ceiling, and no one knew whose memory that was. `phys_footprint` is the figure Activity Monitor and `top` show, and the peak a world reports ([ADR 0035](0035-a-vm-run-reports-its-worlds-memory.md)).

A diagnosis on 2026-12-09, with `vmmap`, `footprint` and `vm_stat` (not recorded; the figures below that are recorded are in Consequences), found that the extra is not memory:

- At the build's peak, `footprint --vmObjectDirty` showed the runner's VM objects holding 1949 MB, the guest near its ceiling, while `phys_footprint` was 3207 MB. The system's anonymous pages had grown by about the 1.9 GB the objects hold, not by 3.1 GB.
- Memory only the guest touched (a file in its `/tmp`) was charged once, and so was a file read through a share into pages the guest had never used. A file written through a share was charged twice: 1 GiB written, about 2 GiB charged, 1 GiB held. So was a share read into pages the guest had used before.
- The second charge did not go with time or with `sync`, and it went at once when the guest freed the pages.

The rule this shows: macOS charges a page of guest memory once for the guest's mapping, and once more for the VMM's own mapping when the guest touched the page first. libkrun's devices reach guest memory through the VMM's mapping: virtio-fs writes a file with `pwritev` straight from the guest's pages, and reads into them. A build writes its whole `target` folder through the share, so the pages those writes came from, which the guest keeps in its file cache, were charged twice for as long as the guest kept them. A copy through a buffer of the VMM's own would not help: the copy reads the page through the same mapping.

The charge belongs to the VMM's page table entries, not to the pages: replacing the VMM's mapping of a range with the same memory (`mach_vm_remap` of the range onto itself, shared, overwriting) keeps every page and what it holds, keeps the hypervisor's mapping, and ends the charge until the VMM touches the page again.

## Decision

- **An eighth patch to the pinned libkrun** (`libkrun/guest-memory-charged-once.patch`, build `1.19.8-ampoule.8`): in the replace mode of free page reporting, which the runner sets on macOS ([ADR 0070](0070-a-world-gives-back-the-memory-its-guest-frees.md)), the VMM's worker thread remaps each 2 MiB block of guest RAM onto itself every 2 s. The pages, what they hold and the guest's mapping stay as they are; the VMM's page table entries for them go, and its next access maps the page again.
- **It runs on the thread that replaces blocks for free page reports,** under the same lock, so a remap never races a replacement and never maps an old block back. A block that cannot be remapped stays as it was, and the first failure of a sweep is logged.
- **The firmware and the shared memory regions are left alone,** as replace mode leaves them. Without replace mode nothing changes.
- **Linux is not changed.** KVM charges guest memory differently, and the patch is in the macOS code of libkrun only.
- **The runner pins the new build** (`sys::PINNED_BUILD`), so a runner with the old library refuses to start as before.

## Consequences

Measured on 2026-12-09 on an Apple M5 Pro, macOS 27.2, with the default policy (2048 MiB), through ledgerbook (`vm-memory-charge-write`, 5 runs a cell, image `e781b385f299` whose agent keeps the file cache; `vm-memory-charge-build`, 3 runs a cell, image `cf51e94d86ba`, ADR 0070's build; runs interleaved, all passed). Medians, with the range where the spreads are close:

| Measure | Before (`1.19.8-ampoule.7`) | After (`1.19.8-ampoule.8`) |
|---|---|---|
| Idle footprint | 118 MiB | 91 MiB |
| Idle, held by the VM objects | 97 MiB | 97 MiB |
| Footprint 1 s after a 1 GiB write to a share | 2170 MiB | 1119 MiB |
| Held by the VM objects then | 1124 MiB | 1123 MiB |
| Peak footprint of the build | 3348 MiB (3336–3396) | 2494 MiB (2438–2793) |
| Footprint as the build ends | 2834 MiB | 1691 MiB |
| Footprint 120 s after the build | 1016 MiB (892–1020) | 638 MiB (376–754) |
| Build time | 56.9 s (56.9–57.1) | 57.5 s (57.5–58.3) |
| Whole write run (boot, write, checks, stop) | 36.5 s (36.2–36.7) | 39.5 s (39.2–39.6) |

Every write run checked that nothing was lost: the written file's SHA-256 in the guest, from its cache and read again after a drop of the guest's caches, was the host's, and a 512 MiB file in the guest's `/tmp` was unchanged after 7 s. The machine tests of `ampoule-krun` pass against real microVMs with the new library.

**Positive**
- A world's `phys_footprint`, what Activity Monitor shows and [ADR 0035](0035-a-vm-run-reports-its-worlds-memory.md) reports, is the memory it holds once the guest's I/O settles: after a 1 GiB write, 1119 MiB charged against 1123 MiB held, where 2170 MiB was charged before.
- A build's peak falls by about 850 MiB, to 2494 MiB, and an idle world is charged 91 MiB instead of 118 MiB.

**Negative**
- Every 2 s the worker makes one Mach call per 2 MiB block of guest RAM (1024 for the default 2048 MiB), under the VMM's lock, and the devices map again the pages they touch next, such as the virtqueues. The build took 1% longer (57.5 s against 56.9 s; the spreads do not overlap), and the whole write run 8% longer (39.5 s against 36.5 s); which of its steps is slower was not measured.
- The build's peak is still about 350 MiB above the guest's ceiling and the runner's own memory together. It was not broken down; the pages the devices touched since the last sweep are the likely part.
- The patch is ampoule's: libkrun upstream does not have it, and it rests on how XNU charges a page mapped by both a VM and its process. The machine test `a_page_the_guest_wrote_through_a_share_is_charged_once` fails when a page written through a share is charged twice, as it is with `1.19.8-ampoule.7`; a unit test in the patch checks that a remap keeps the pages, what they hold and the guest's mapping, and ends the charge.
- A runner built against an earlier libkrun refuses to start until it is rebuilt with this one.

## Alternatives considered

- **Report the memory the VM objects hold instead of `phys_footprint`.** Activity Monitor and `top` would still show twice the memory, and no public call gives the objects' figure.
- **Copy through a buffer in virtio-fs.** The copy reads the guest's page through the VMM's mapping, which is what charges it a second time.
- **Touch all guest RAM from the VMM at boot,** so the VMM's mapping comes first. The whole ceiling would be charged from the start, which undoes [ADR 0070](0070-a-world-gives-back-the-memory-its-guest-frees.md).
- **Take the VMM's access away and give it back (`mprotect`).** A device thread that touched guest memory in between would crash the VM; the remap replaces the range in one step, under the map's lock.
- **Drop the guest's file cache more often.** It lowers the extra but does not end it (the pages a program keeps mapped stay), and every file read again comes from the host.
- **Remap after each device request.** It would cost a Mach call per request; a sweep every 2 s costs the same whatever the load.

## Open questions

- **What the rest of the build's peak is,** and whether a shorter interval removes it at an acceptable cost; and which step of the write run is slower, and why.
- **Upstream.** The patch would serve every user of libkrun's replace mode on macOS. Whether to offer it upstream is the owner's decision.
- **Linux.** How a Linux host charges a world was not measured.

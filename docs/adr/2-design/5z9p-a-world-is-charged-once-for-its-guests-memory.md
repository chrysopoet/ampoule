+++
id = "5z9p"
title = "A world is charged once per page"
date = 2026-12-09
needs = ["cz6e"]
amends = []
supersedes = []
+++
# ADR 5z9p: A world is charged once per page

Approved by the owner on 2026-12-09 ("fix About 1.3 GiB unexplained during a build … do whatever you can to fix it. i approve").

## Context

[ADR cz6e](../1-product/cz6e-ampoule-product.md) left one question open: during a build the runner's `phys_footprint` rose well above the guest's memory ceiling (the figures are in [the evidence](../../evidence/2026-12-09-5z9p-a-world-is-charged-once-for-its-guests-memory.toml)), and no one knew whose memory that was. `phys_footprint` is the figure Activity Monitor and `top` show, and the peak a world reports ([ADR cz6e](../1-product/cz6e-ampoule-product.md)).

A diagnosis on 2026-12-09, with `vmmap`, `footprint` and `vm_stat`, found that the extra is not memory. Its observations are in [the evidence](../../evidence/2026-12-09-5z9p-a-world-is-charged-once-for-its-guests-memory.toml):

- At the build's peak the runner's VM objects held the guest's memory, while `phys_footprint` was well above what they held. The system's anonymous pages had grown by about what the objects hold.
- A file written through a share was charged twice, and so was a share read into pages the guest had used before. Memory only the guest touched, and a file read into pages the guest had never used, was charged once.
- The second charge did not go with time or with `sync`, and it went at once when the guest freed the pages.

The rule this shows: macOS charges a page of guest memory once for the guest's mapping, and once more for the VMM's own mapping when the guest touched the page first. libkrun's devices reach guest memory through the VMM's mapping: virtio-fs writes a file with `pwritev` straight from the guest's pages, and reads into them. A build writes its whole `target` folder through the share, so the pages those writes came from, which the guest keeps in its file cache, were charged twice for as long as the guest kept them. A copy through a buffer of the VMM's own would not help: the copy reads the page through the same mapping.

The charge belongs to the VMM's page table entries, not to the pages: replacing the VMM's mapping of a range with the same memory (`mach_vm_remap` of the range onto itself, shared, overwriting) keeps every page and what it holds, keeps the hypervisor's mapping, and ends the charge until the VMM touches the page again.

## Decision

- **An eighth patch to the pinned libkrun** (`libkrun/guest-memory-charged-once.patch`, build `1.19.8-ampoule.8`): in the replace mode of free page reporting, which the runner sets on macOS ([ADR cz6e](../1-product/cz6e-ampoule-product.md)), the VMM's worker thread remaps each 2 MiB block of guest RAM onto itself every 2 s. The pages, what they hold and the guest's mapping stay as they are; the VMM's page table entries for them go, and its next access maps the page again.
- **It runs on the thread that replaces blocks for free page reports,** under the same lock, so a remap never races a replacement and never maps an old block back. A block that cannot be remapped stays as it was, and the first failure of a sweep is logged.
- **The firmware and the shared memory regions are left alone,** as replace mode leaves them. Without replace mode nothing changes.
- **Linux is not changed.** KVM charges guest memory differently, and the patch is in the macOS code of libkrun only.
- **The runner pins the new build** (`sys::PINNED_BUILD`), so a runner with the old library refuses to start as before.

## Consequences

The effect was measured on the machine of [ADR cz6e](../1-product/cz6e-ampoule-product.md), with the default policy, and is in [the evidence](../../evidence/2026-12-09-5z9p-a-world-is-charged-once-for-its-guests-memory.toml), with the checks that every run made of what the guest wrote.

**Positive**
- A world's `phys_footprint`, what Activity Monitor shows and [ADR cz6e](../1-product/cz6e-ampoule-product.md) reports, is close to the memory it holds once the guest's I/O settles.
- A build's peak falls, and an idle world is charged less.

**Negative**
- Every 2 s the worker makes one Mach call per 2 MiB block of guest RAM, under the VMM's lock, and the devices map again the pages they touch next, such as the virtqueues. The build and the whole write run take longer; the figures are in the evidence, and which step is slower was not measured.
- The build's peak is still above the guest's ceiling and the runner's own memory together. It was not broken down; the pages the devices touched since the last sweep are the likely part.
- The patch is ampoule's: libkrun upstream does not have it, and it rests on how XNU charges a page mapped by both a VM and its process. The machine test `a_page_the_guest_wrote_through_a_share_is_charged_once` fails when a page written through a share is charged twice, as it is with `1.19.8-ampoule.7`; a unit test in the patch checks that a remap keeps the pages, what they hold and the guest's mapping, and ends the charge.
- A runner built against an earlier libkrun refuses to start until it is rebuilt with this one.

## Alternatives considered

- **Report the memory the VM objects hold instead of `phys_footprint`.** Activity Monitor and `top` would still show twice the memory, and no public call gives the objects' figure.
- **Copy through a buffer in virtio-fs.** The copy reads the guest's page through the VMM's mapping, which is what charges it a second time.
- **Touch all guest RAM from the VMM at boot,** so the VMM's mapping comes first. The whole ceiling would be charged from the start, which undoes [ADR cz6e](../1-product/cz6e-ampoule-product.md).
- **Take the VMM's access away and give it back (`mprotect`).** A device thread that touched guest memory in between would crash the VM; the remap replaces the range in one step, under the map's lock.
- **Drop the guest's file cache more often.** It lowers the extra but does not end it (the pages a program keeps mapped stay), and every file read again comes from the host.
- **Remap after each device request.** It would cost a Mach call per request; a sweep every 2 s costs the same whatever the load.

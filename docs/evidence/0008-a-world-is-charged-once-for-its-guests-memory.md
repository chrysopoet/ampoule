# Evidence for ADR 0008: a world is charged once per page

The decision is in [ADR 0008](../adr/0008-a-world-is-charged-once-for-its-guests-memory.md). The question it answers was left open by [ADR 0001](../adr/0001-ampoule-product.md): during a build the runner's `phys_footprint` peaked about 1.3 GiB above the guest's 2048 MiB ceiling.

## 2026-12-09: Diagnosis, 2026-12-09

With `vmmap`, `footprint` and `vm_stat` (not recorded as a run; the figures here are the observations):

- At the build's peak, `footprint --vmObjectDirty` showed the runner's VM objects holding 1949 MB, the guest near its ceiling, while `phys_footprint` was 3207 MB. The system's anonymous pages had grown by about the 1.9 GB the objects hold, not by 3.1 GB.
- A file written through a share was charged twice: 1 GiB written, about 2 GiB charged, 1 GiB held. A share read into pages the guest had used before was also charged twice. Memory only the guest touched (a file in its `/tmp`), and a file read through a share into pages the guest had never used, was charged once.
- The second charge did not go with time or with `sync`, and it went at once when the guest freed the pages.

## 2026-12-09: After the patch

Measured on the machine of [ADR 0001](../adr/0001-ampoule-product.md), with the default policy (2048 MiB), through ledgerbook (`vm-memory-charge-write`, 5 runs a cell, image `e781b385f299` whose agent keeps the file cache; `vm-memory-charge-build`, 3 runs a cell, image `cf51e94d86ba`, ADR 0001's build; runs interleaved, all passed). Medians, with the range where the spreads are close:

| Measure | Before (`1.19.8-ampoule.7`) | After (`1.19.8-ampoule.8`) |
|---|---|---|
| Idle footprint | 118 MiB | 91 MiB |
| Idle, held by the VM objects | 97 MiB | 97 MiB |
| Footprint 1 s after a 1 GiB write to a share | 2170 MiB | 1119 MiB |
| Held by the VM objects then | 1124 MiB | 1123 MiB |
| Peak footprint of the build | 3348 MiB (3336 to 3396) | 2494 MiB (2438 to 2793) |
| Footprint as the build ends | 2834 MiB | 1691 MiB |
| Footprint 120 s after the build | 1016 MiB (892 to 1020) | 638 MiB (376 to 754) |
| Build time | 56.9 s (56.9 to 57.1) | 57.5 s (57.5 to 58.3) |
| Whole write run (boot, write, checks, stop) | 36.5 s (36.2 to 36.7) | 39.5 s (39.2 to 39.6) |

- Every write run checked that nothing was lost: the written file's SHA-256 in the guest, from its cache and read again after a drop of the guest's caches, was the host's, and a 512 MiB file in the guest's `/tmp` was unchanged after 7 s.
- The machine tests of `ampoule-krun` pass against real microVMs with the new library.
- The build took 1% longer (57.5 s against 56.9 s; the spreads do not overlap), and the whole write run 8% longer (39.5 s against 36.5 s). Which of its steps is slower was not measured.
- The build's peak is still about 350 MiB above the guest's ceiling and the runner's own memory together. It was not broken down; the pages the devices touched since the last sweep are the likely part.

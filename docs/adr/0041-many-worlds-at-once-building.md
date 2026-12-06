---
number: 0041
title: "Many worlds at once, building: the cost of concurrent Rust builds in the VM sandbox, and what the measurements say for serving callers"
type: piece
status: Approved
date: 2026-12-06
amends: []
needs: [0040]
---
# ADR 0041: Many worlds at once, building: the cost of concurrent Rust builds in the VM sandbox, and what the measurements say for serving callers

## Context

[ADR 0039](0039-many-worlds-at-once.md) measured N worlds at once with a command that does nothing (`true`). Its figures are a floor: 207 ms and 83 MiB per world, flat from N = 1 to N = 8, with every copy passing. They do not show what a world costs when it does work, and a world that does work holds more memory, which on a Mac comes from the same budget as the model's ([ADR 0004](0004-the-sandbox-mechanism.md)).

A realistic unit of work for an agent in this sandbox is a build. The first smoke run on this Mac (not a measurement, not recorded) built a 400-line Rust crate with no dependencies, `cargo build --release --offline`, in a guest with the Rust 1.100.1 pack and the Zig 0.17.1 C compiler pack, which provides the linker ([ADR 0031](0031-the-c-compiler-pack.md)). The build succeeded, the binary ran, and the world's peak footprint was about 967 MiB, against 83 MiB for `true`.

No field check of other sandboxes' build costs was made for this ADR; the comparison here is with ADR 0039's own floor of `true`.

### What the measurements so far show

Stored here, since the measurements are recorded in ledgerbook and ADR 0039 is the record of its own result.

1. **Concurrency costs little time for a world that does nothing.** Measured in [ADR 0039](0039-many-worlds-at-once.md): 207 ms at N = 1, 229 ms at N = 4, 273 ms at N = 8, all copies passing.
2. **Each world's memory is flat with N, for a world that does nothing.** About 83 MiB at every N. A world that builds is measured by this ADR's grid.
3. **The sum of memory over worlds is an upper bound** of the memory they held at one time, since their peaks need not coincide. It is recorded as a sum, not as a peak.
4. **For serving callers on one machine, no pool and no snapshot restore is needed for booting** ([ADR 0039](0039-many-worlds-at-once.md)). Whether a server can admit a build at once depends on the memory of the builds, which this ADR's grid measures.
5. **Not decided here:** whether ampoule serves callers, and how a server limits them. A decision on that is an ADR of its own, which needs these figures.

## Decision

- **The workload is one fixed build.** A Rust crate of 400 generated functions and no dependencies, kept in `measurements/adr-0041/crate`, built with `cargo build --release --offline --target-dir /tmp/target`, and then run. Each copy is one `ampoule vm run --init --json` of that command over its own copy of the crate, under `measurements/adr-0041/policy.toml`: the Rust 1.100.1 and Zig 0.17.1 packs, 2 GiB of memory, 2 processors, no host. The build's target folder is inside the guest, so copies share nothing.
- **The grid is N = 1, 2 and 4 copies at once**, with one warm-up and ten recorded repetitions each, through a `ledgerbook` spec with `copies` and `[[observe]]` ([ledgerbook ADR 0024](https://github.com/chrysopoet/ledgerbook), [ADR 0025](https://github.com/chrysopoet/ledgerbook)). N = 8 is not in the grid: eight worlds of about a gigabyte each is 8 GB on a machine with 24 GiB, and the sum criterion below asks what that means before anyone measures it.
- **Recorded:** `copy_time_median` and `copy_time_max` (the whole build, boot and stop included), `copies_passed`, `world_peak_footprint` (ADR 0040's `usage`), and their `_median`, `_max` and `_sum`.
- **Criteria, proposed here, set by the owner before the measurement:**

| Criterion | How it is checked |
|---|---|
| At N = 4, the median `copy_time_median` is at most 2 times its median at N = 1, and every copy passes | `ledgerbook compare` of the groups `4` and `1` on `copy_time_median`, and `copies_passed` |
| The median world's peak footprint at N = 4 is within 10% of its median at N = 1 | `summary` of `world_peak_footprint_median` for groups `1` and `4` |
| The sum of the world footprints at N = 4 is recorded, and compared with the machine's memory | `summary` of `world_peak_footprint_sum`; no limit is set until it is seen |

If the first criterion fails, the cost of a build grows with the number of builds running at once, and the server's admission limit is set by that growth. If it holds, a limit on the number of builds is not needed for time, and one on memory is still needed.

## Consequences

**Positive**
- The next decision about serving callers rests on a unit of work an agent does, not on `true`.
- The measurement uses the spec and the fields the product already has, with no script of its own.

**Negative**
- Each run takes seconds, and a build of 400 functions is not the largest build an agent does. The figures are for one size.
- Only the arm64 build is measured. Linux and Windows have not run the VM sandbox.

### Results

Measured (ledgerbook, measurement `many-worlds-build`, 2026-12-06, this Mac: Apple M5 Pro, 24 GiB, 15 cores; release build on branch `measure-build-world`; the `base` image 3aeb9e5a; Rust 1.100.1 and Zig 0.17.1 packs; 2 GiB and 2 processors per world; one warm-up and ten recorded runs per group; spec in `measurements/adr-0041/`). Median and range:

| N | Build time per copy, median (range) | Copies passed | World's peak footprint, median (range) | Sum of the copies' footprints, median |
|---|---|---|---|---|
| 1 | 5.44 s (5.30–5.53) | 1 of 1, every run | 973 MiB (967–1012) | 973 MiB |
| 2 | 5.61 s (5.53–5.85) | 2 of 2, every run | 973 MiB (967–1000) | 1,947 MiB |
| 4 | 6.48 s (6.39–6.75) | 4 of 4, every run | 981 MiB (968–1012) | 3,929 MiB (3.84 GiB, 16% of this machine's memory) |

- **Criterion 1 holds:** at N = 4 the median build time is 1.19 times N = 1 (limit 2×), and every copy passed in every run. N = 2 is within the noise of N = 1.
- **Criterion 2 holds:** the median world's footprint at N = 4 is 0.9% above N = 1 (limit 10%).
- **Criterion 3 is recorded:** four concurrent builds hold about 3.8 GiB together, as a sum of their own peaks, which is an upper bound. No limit is set here; the sum is what a server's admission limit would be measured against.

**Not verified:** N = 8, which the grid leaves out on purpose; Linux and Windows; a larger crate.

## Alternatives considered

- **A model in the guest.** Not measured: the earlier spike ([ADR 0002](0002-how-the-sandbox-mechanism-is-chosen.md)) found llama.cpp with Vulkan in a guest did not finish starting. A model workload belongs to the native sandbox, which runs an engine on the host, and is a separate measurement.
- **A crate with dependencies from crates.io.** Rejected: it needs the network, and the policy grants no host for it. A vendored set of dependencies would be a second workload to keep.
- **N = 8 in this grid.** Rejected for now: a gigabyte per world at eight worlds is memory the machine may not have, and the sum criterion is there to ask that first.

## Open questions

- **The workload's size.** One size, 400 functions. A second size would show how the cost grows with the build; the owner decides whether it is worth a second grid.

---
number: 0043
title: "Containers come from a free list shared by every profile, so their number follows the peak of concurrent programs"
type: piece
status: Approved
date: 2026-12-06
amends: [0014, 0042]
needs: [0014, 0042]
---
# ADR 0043: Containers come from a free list shared by every profile, so their number follows the peak of concurrent programs

## Context

On macOS a program runs in a helper signed with entitlements ([ADR 0014](0014-the-engine-sandbox-on-macos.md)). Its container is `~/Library/Containers/<bundle identifier>`, and the identifier is made from the profile (a hash of the entitlements) and the slot. [ADR 0014](0014-the-engine-sandbox-on-macos.md) gives each profile four slots, so every profile keeps its own containers.

[ADR 0042](0042-the-native-sandbox-runs-a-folder-in-place.md) puts the program's folder and each file into the entitlements. A profile is therefore one per distinct set of paths, which means one per model. Each profile creates up to four containers, and macOS never removes a container. Measured on this Mac, the number of `org.chrysopoet.ampoule.cell.*` containers grew with each model:

- Ten new model paths, one run each, added ten containers and ten profile folders. Removing them from ampoule's side left the containers in place, since macOS refuses the removal of a container's metadata file from the command line.
- Each container is empty after a run, but is about 30 KB, and it stays.

A cap on slots would limit the number of programs that run at once, which the owner does not accept.

Two facts were measured on this Mac with the entitlements of the two helpers differing:

- **A container can be shared by profiles.** Helper A, with the App Sandbox alone, wrote a file into a container. Helper B, with the App Sandbox and a read-only grant, carried the same bundle identifier and read the file. One run each, against one existing container.
- **A new profile costs about 0.6 s on top of a warm start.** Ten new model paths, one run each, took 718 to 841 ms for paths 2 to 10 and 1.60 s for the first. The same path again took 126 ms (10 runs). The cost is paid once per profile, and only the first start of a model pays it.

### Field check (2026-12-06, from documentation known to the author; not searched on the web)

| How others do it | Good | Bad |
|---|---|---|
| **Docker, Podman:** a container per run, removed at its end | Each run is isolated; the runtime removes it | Linux containers; the macOS container of a helper cannot be removed by a program |
| **Xcode and iOS simulators:** a fixed set of simulator devices, reused by name | Bounded by the number a user creates | Devices are created by the user, not by a program |
| **App Sandbox apps:** one container per app | Simple | One app means one container; a helper of many programs is not an app |

ampoule stands out by keeping isolation for each running program while keeping the number of containers at the peak of use, not at the number of programs or models ever run.

## Decision

- **Containers form one free list for every profile.** A container's identifier is named for its index in the list, `org.chrysopoet.ampoule.cell.<index>.00`, and not for a profile. The index is an eight-digit hex number, as the identifier has it now, and the index count is the peak of programs running at once.
- **A start takes an idle container from the list.** It locks the container's lock file, empties the container's `Data` folder as now, and runs the program in it. If no container is idle, the start creates the next index, with no cap. The start does not wait for a container that is busy, so a start never fails for want of a slot.
- **Stopping or dropping a service empties the container and gives it back to the list.** A container is never released while a program still runs in it.
- **A profile keeps its helpers, not its containers.** The container's identifier is written into the helper binary, so each profile needs one signed helper per container it runs in: `~/.chrysopoet/ampoule/cells/<profile>/<index>/`, each a file of about 476 KB, made on the first start of that profile in that container. The helper is signed with the profile's entitlements, as now. Helper files grow with profiles and peak concurrency, not containers; they can be deleted by ampoule.
- **Lock files live in one folder** for the whole list, so two processes of one user cannot take the same container.
- **The list is not reset.** Its containers stay after their runs, as macOS requires, and are reused.

## Consequences

**Positive**
- **No cap on programs.** A start is never refused or made to wait for a container held by another program or another model.
- **Bounded containers.** The number of containers equals the most programs ever running at once, and does not grow with the number of models.
- **Isolation during a run.** A running program has its own container, so one program cannot read another's files, as now.

**Negative: what is weaker or costs more**
- **Peak growth is permanent.** Running eight programs at once once keeps eight containers. A user who runs many at once keeps many. The cost is bounded, but it is not released.
- **Profile helpers still grow with models.** Each model path makes one profile, with a helper file of about 476 KB. Those files are removable by ampoule, but this ADR does not decide when. Open question below.
- **A new profile still costs about 0.6 s once**, as measured.
- **The identifier does not name the profile.** Logs and macOS's own tools that show a container by identifier no longer say which profile ran in it. The run's report would name its profile instead; this is not built yet.

**Negative: what is not covered**
- The containers that exist before this ADR is implemented are not removed by it. Their removal needs the terminal app to have Full Disk Access or App Management, which the owner grants (see Open questions).
- Whether macOS keeps a container shared by helpers of several profiles under heavy concurrency is measured for two helpers and one run each. It needs a test with many concurrent programs.

## Alternatives considered

- **Keep a pool of four slots per profile (ADR 0014).** Containers grow with models, one set per profile. Rejected: it is the growth the owner does not accept.
- **A single shared pool of four slots.** Bounded, but it caps the programs running at once, across every model. Rejected by the owner.
- **A single shared pool with a higher cap, such as sixteen.** Bounded, and only refused at the cap. Rejected as the design, because it still refuses a start, but kept as the fallback if the free list cannot be made to work.
- **One container per run, deleted at the end.** The best isolation. Not possible: macOS does not remove a helper's container.
- **Hard links of models into one fixed folder, granted once** (noted in ADR 0042). One profile for every model, and containers still need the free list. Not decided here.

## Open questions

- **When to remove a profile's helper.** Options: never, a fixed number of profiles kept, or those unused for a number of days. Not decided.
- **The existing containers.** Their removal needs the owner to grant Full Disk Access or App Management to the terminal. Not decided here; ampoule cannot remove them.
- **Concurrency tests.** Whether many helpers of many profiles can share one container, with runs starting and stopping together, is not measured. It needs a test before implementation.

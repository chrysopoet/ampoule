# ADR chrysopoet/ampoule/q7da: A folder a world cannot hold is refused before it starts, naming what to skip

## Context

The belljar packs what the guest is shown into one image, and an image over 16 GiB is refused ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md) hides caches, so what remains is source and plain ignored folders). A project that still shows more, such as a folder of other repositories, started the world, packed for a long time and failed as `guest_lost`. That says nothing of the cause or of what to change.

## Decision

- **The size of what the guest would be shown is checked first.** The core's `Unseen` weighs the folder with the same rules that decide what is shown, so a hidden cache or a skipped path adds nothing. The walk stops as soon as the sum passes the limit.
- **Past the limit, the start is refused with `workspace_too_large`.** The error carries the size shown, the limit and the three biggest top-level entries with their sizes, as data. Exit code 2: the request is refused, and the caller can change it.
- **The belljar adapter asks, at the start of `boot`.** The limit is the belljar's image size, which it owns. Nothing is started, signed or copied before the answer.
- **The library names no setting.** The command adds what to do: list what the commands do not need in `skip` in the policy ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md)).

### What it costs

Measured with ledgerbook (`measurements/weigh/weigh.toml`, measurement `ampoule-weigh`): weighing a folder of 50,000 files and a tagged 20,000-file cache, 3 warm-up and 15 recorded runs. 81 to 107 ms, median 84 ms, every run passing (claim c6).

## Consequences

**Positive**

- A too-large folder is refused in about a tenth of a second, with the names that make it large.
- The error has its own code, so a script matches it, and not `guest_lost`.

**Negative**

- The limit is the image's. The root and the grants share the image space, so a folder slightly under the limit may still be lost for another reason.
- The walk costs time in proportion to the files shown, on every start of a world that has an overlay. It is the cost of the file listing the packing does anyway.
- Linux and Windows are not verified: the belljar tier is macOS only. The weighing and the error run on every system.

## Alternatives considered

- **Let the belljar refuse when it packs.** It refuses only after the work, and its error carries no names. Rejected.
- **Hide the biggest folders by size.** A size says nothing of what a folder is for ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md)). Rejected.
- **Put the hint in the library error.** A library says what happened, not what to type. Rejected.

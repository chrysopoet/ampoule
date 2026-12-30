+++
id = "chrysopoet/ampoule/q7da"
area = "design"
needs = ["chrysopoet/ampoule/47ha"]

[[claim]]
id = "c1"
text = "A folder within the limit is not heavy"
check = "test crates/ampoule-sandbox/src/view.rs::a_folder_within_the_limit_is_not_heavy"

[[claim]]
id = "c2"
text = "A folder past the limit names its biggest entries, biggest first"
check = "test crates/ampoule-sandbox/src/view.rs::a_folder_past_the_limit_names_its_biggest_entries"

[[claim]]
id = "c3"
text = "What the guest is not shown does not weigh"
check = "test crates/ampoule-sandbox/src/view.rs::what_the_guest_is_not_shown_does_not_weigh"

[[claim]]
id = "c4"
text = "The belljar refuses a folder past the image with workspace_too_large, naming the biggest entry, and starts nothing"
check = "test crates/ampoule-belljar/tests/too_large.rs::a_folder_past_the_image_names_what_to_skip_and_starts_nothing"

[[claim]]
id = "c5"
text = "A skipped folder is not counted"
check = "test crates/ampoule-belljar/tests/too_large.rs::a_skipped_folder_is_not_counted"

[[claim]]
id = "c6"
text = "Weighing 50,000 files takes at most 200 ms at the median, every run passing"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-weigh --group files-50000 --require-median-at-most weigh_ms=200"

[[claim]]
id = "c7"
text = "The command refuses with exit code 2 and names the policy's skip"
check = "command cargo test --offline -p ampoule-cli --bin ampoule a_folder_too_large_is_refused_and_the_command_names_the_policys_skip"

[[claim]]
id = "c8"
text = "The schema lists workspace_too_large"
check = "test crates/ampoule-cli/tests/cli.rs::the_schema_lists_every_error_code_and_matches_its_snapshot"
+++
# A folder a world cannot hold is refused before it starts, naming what to skip

## Context

The belljar packs what the guest is shown into one image, and an image over 16 GiB is refused ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md) hides caches, so what remains is source and plain ignored folders). A project that still shows more, such as a folder of other repositories, started the world, packed for a long time and failed as `guest_lost`. That says nothing of the cause or of what to change.

## Current State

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

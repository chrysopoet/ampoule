+++
id = "chrysopoet/ampoule/zkbg"
area = "design"
needs = ["chrysopoet/ampoule/47ha"]

[[claim]]
id = "c1"
text = "A seed shows its entries under a hidden path of the composed folder, and a guest's write there goes to the upper folder, never to the image"
check = "test crates/ampoule-belljar/src/compose.rs::a_seed_shows_under_a_hidden_path_and_takes_no_write"

[[claim]]
id = "c2"
text = "A seed at a path the guest is shown is refused with seed_path_shown before a copy is made"
check = "test crates/ampoule-consumer/tests/seeds.rs::a_seed_at_a_path_the_guest_is_shown_is_refused_and_leaves_no_copy"

[[claim]]
id = "c3"
text = "A change at or under a seed is set aside as ignored, and one beside it is reviewed"
check = "test crates/ampoule-sandbox/src/run.rs::a_change_at_a_seed_is_set_aside_and_one_beside_it_is_kept"

[[claim]]
id = "c4"
text = "The receipt names each seed, and a seeded copy is kept with nothing at the seed's path in its list or patch"
check = "test crates/ampoule-consumer/tests/seeds.rs::the_receipt_names_each_seed"

[[claim]]
id = "c5"
text = "Keeping a seeded copy removes the guest's writes at the seed's path, puts nothing of the caller's hidden folder back, and follows no link the guest made"
check = "test crates/ampoule-clone/src/layer.rs::dropping_seeds_removes_the_guests_writes_and_puts_back_nothing_of_the_callers_folder"

[[claim]]
id = "c6"
text = "A seed's image whose SHA-256 differs from its digest is refused with seed_changed"
check = "test crates/ampoule-vm/src/seeds.rs::a_seed_whose_image_differs_from_its_digest_is_refused"

[[claim]]
id = "c7"
text = "seed make keeps only the named paths and follows no link"
check = "test crates/ampoule-belljar/src/seed.rs::seed_make_holds_only_the_named_paths_and_follows_no_link"

[[claim]]
id = "c8"
text = "seed make, list and delete work from the command, and each refusal has its code"
check = "test crates/ampoule-cli/tests/cli.rs::a_seed_is_made_listed_and_deleted_and_each_refusal_has_its_code"

[[claim]]
id = "c9"
text = "In a real VM a seed is shown read only, a seeded copy kept and applied never reaches the seed's path, and a seed over a shown path is refused"
check = "command AMPOULE_TEST_TOOLCHAINS=\"$HOME/.chrysopoet/ampoule/toolchains\" cargo test --quiet -p ampoule-cli --test cli vm::a_real_run_is_shown_a_seed_read_only_and_never_applies_it -- --ignored --exact --test-threads 1"
+++
# A hidden cache path may start from a seed image, read only and copied on write

## Context

A session's copy is a layer over the project folder, and a cache folder of the project, such as cargo's `target/`, is hidden and opaque, so the guest's build folder starts empty ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md)). Every run therefore builds every dependency again. A full `cargo test` of a small workspace spent about 21 s of its 22 s overhead on that build. A second build in the same world, after every source file of the workspace was touched, took about 1 s. So the dependencies are the cost, not the project's own crates.

A cache that one run writes and a later run reads would remove that cost, and would let a run leave something that a later run trusts and runs: a changed object in the build folder, linked into the next test binary. A run executes the project's code, which an agent may have changed, so such a cache lets one bad run outlive itself.

## Current State

- **A seed is a carboy image that a hidden path of the copy starts from.** `vm session --seed PATH=DIGEST` puts the image under the copy's own upper folder at `PATH`, in overlayfs's form: the guest sees the image's entries there, and what it writes there goes to the copy, never to the image. The image is mapped read only, as a toolchain's disk is. Each run's writes end with its copy, so no run can leave anything for another through a seed.
- **Only a hidden path takes a seed.** `PATH` is relative and inside the project, and the guest is shown nothing of the project folder there: the path is absent from it, or hidden ([ADR 47ha](2026-12-17-120531-47ha-the-guest-is-not-shown-caches-or-skipped-paths-of-the-projec.md)). A seed over a shown path would hide the project's own files, so it is refused with `seed_path_shown`. The changes at a seed's path are ignored changes, as any write at a hidden path is.
- **Seeds are kept per workspace, named by their SHA-256, and checked before use.** `seed make` writes an image of a kept copy's path into the workspace's seed folder, keeping only the paths given with `--only`, following no link and holding no device. It records a label the caller gives, for `seed list`. `seed delete` removes one. Before a world starts, the image's SHA-256 is compared with the digest asked for, and a difference is `seed_changed`; a digest with no image is `seed_not_found`.
- **A seeded copy may be kept, without its seeds.** `--keep` first removes what the copy holds at or under a seed's path, and puts nothing of the project folder back there, since a discard would copy the hidden files into the copy that a later session shows; so `kept patch` and `kept apply` never reach what the guest wrote there, and a seed is made only from a copy whose session had no seed. A kept copy is opened with no seed (`--kept` with `--seed` is a usage error), so a seed never sits under a copy that outlives its run.
- **The receipt names each seed** by its path and digest, beside the root image's digest, so a run's result says what it was built over.
- **ampoule does not know what a seed holds.** It does not make one by running anything, and it has no rule of any build tool. The caller decides what is safe to put in one, such as a build of only the registry's packages made by a world that runs none of the project's code, and makes it with a kept session and `seed make`.

## Consequences

**Positive**

- A run can start from a built cache, so it pays only for what differs, while no run writes into anything another run reads.
- The seed is checked by its digest and named in the receipt, so a changed image is refused and a run's build is traceable to it.
- The mechanism is the root image's, one more read-only lower, so the composition and its tests stay one shape.

**Negative**

- What goes into a seed is the caller's responsibility: ampoule keeps it from changing, not from being wrong.
- A seed takes disk per workspace until it is deleted; the caller replaces it when its inputs change.
- Linux and Windows are not verified: the belljar tier is macOS only.

## Alternatives considered

- **A writable cache folder per workspace, shared by every run.** The cheapest, and a run can leave a changed object in it that a later run links and runs. Rejected: it weakens the isolation between runs.
- **A shared cache that each run checks.** A build folder has no checksum of its own outputs to check against; cargo's freshness rests on times and hashes of its inputs, not of what was built. Rejected for lack of a check that would hold.
- **ampoule makes the seed itself, for cargo.** It would put one build tool's rules into the sandbox. Rejected: ampoule is the sandbox, and the build is its caller's.
- **A seed as a disk at its own guest path, with the build tool pointed at it.** A build folder must be writable where the build tool looks for it. Rejected for the copy on write, which needs the seed under the copy's upper folder.

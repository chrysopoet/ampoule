+++
id = "chrysopoet/ampoule/47ha"
area = "design"
needs = ["chrysopoet/ampoule/kk9u", "chrysopoet/ampoule/nbn5"]

[[claim]]
id = "c1"
text = "An ignored folder with a valid cache tag is not shown"
check = "test crates/ampoule-sandbox/src/view.rs::an_ignored_folder_tagged_as_a_cache_is_not_shown"

[[claim]]
id = "c9"
text = "A folder with no tag or a wrong one is shown though ignored"
check = "test crates/ampoule-sandbox/src/view.rs::a_folder_with_no_tag_or_a_wrong_one_is_shown_though_ignored"

[[claim]]
id = "c10"
text = "A review pattern shows a cache"
check = "test crates/ampoule-sandbox/src/view.rs::a_review_pattern_shows_a_cache"

[[claim]]
id = "c2"
text = "A skip pattern hides a path whether or not it is ignored, and a review pattern does not show a skipped path"
check = "test crates/ampoule-sandbox/src/view.rs::a_review_pattern_does_not_show_a_skipped_path"

[[claim]]
id = "c3"
text = "The belljar's composed folder shows the source and a plain ignored folder, hides a cache and a skipped path of the lower folder, and shows what the guest wrote at a hidden path"
check = "test crates/ampoule-belljar/src/compose.rs::an_overlay_does_not_show_a_cache_or_a_skipped_path_of_the_lower_folder"

[[claim]]
id = "c4"
text = "The policy reads skip patterns and refuses an empty or multi-line one with policy_invalid, and a generated policy document with skip patterns reads back"
check = "test crates/ampoule-policy/tests/policy.rs::skip_patterns_are_read_and_an_empty_or_split_one_is_refused"

[[claim]]
id = "c5"
text = "The runner's command line carries review and skip patterns and reads back as made, and they are refused without an overlay"
check = "test crates/ampoule-belljar/src/protocol.rs::a_command_line_reads_back_as_it_was_made"

[[claim]]
id = "c6"
text = "A run in a project with a 500 MiB cache folder starts in at most 300 ms at the median, every run passing"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-world-start --group hides --require-median-at-most start_ms=300"

[[claim]]
id = "c7"
text = "Every run of both groups of the start measurement passed"
check = "command ledgerbook --db \"$HOME/.chrysopoet/workspaces/ampoule/ledgerbook/ledgerbook.db\" summary --measurement ampoule-world-start --require-passed"

[[claim]]
id = "c8"
text = "The schema lists the skip setting of the policy"
check = "test crates/ampoule-cli/tests/cli.rs::the_schema_lists_every_error_code_and_matches_its_snapshot"
+++
# The guest is not shown caches or skipped paths of the project folder

## Context

A run in a world sees the project folder through a layer: the folder is the lower layer, the run's writes go to the upper one ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md), [ADR nbn5](2026-12-14-171811-nbn5-the-belljar-tier-an-adapter-of-the-machine-port-its-world-on.md)). The belljar packs what the guest is shown into one image. A project with a large build folder, such as cargo's `target/`, made that image large: a 500 MiB `target/` added about one second to every start, and an image over 16 GiB is refused and shows as `guest_lost`, which says nothing about the cause.

The guest has no use for most of such a folder. A build in the world writes its own build folder. The files a build tool leaves on the host are for the host's system, and Linux files built in the world are not the host's.

## Current State

- **Hide regenerable folders unless reviewed.** Hide `target/` beside a regular `Cargo.toml`, `__pycache__/` and `.venv/` containing a regular `pyvenv.cfg` even without ignore rules. Marker files cannot be symlinks. Also hide an ignored folder carrying a valid `CACHEDIR.TAG`. A `review` pattern on the folder or a parent shows either kind.
- **`skip` in the policy hides any path.** It takes the same patterns as `review`; a path it matches is not shown, whether or not the project ignores it. `skip` wins over `review`. An empty or multi-line pattern is `policy_invalid`.
- **A hidden folder is opaque.** A folder the guest makes at a hidden path starts empty: nothing of the host's folder shows through, so the guest's `target/` is a fresh one in its layer. What the guest writes is shown as before, and the host's binaries are never replaced by Linux ones.
- **The core decides.** `Hide` and `Unseen` decide which paths count toward the size limit and enter the Belljar overlay. With `skip_ignored = true` the guest loses ignored inputs except paths matched by `review` and the folders needed to reach them. Explicit `skip` always wins. The option defaults to false because builds can depend on ignored inputs. Finding a reviewed descendant may require walking an ignored folder. The runner receives `--skip-ignored` only when enabled, alongside the existing `--review` and `--skip` patterns. Older runners that lack the flag refuse it.

### What it costs

Measured with ledgerbook (`measurements/sandbox-sessions/hide.toml`, measurement `ampoule-world-start`): `vm run -- true` in a project with a 500 MiB `target/` tagged as a cache, 2 warm-up and 7 recorded runs in each group, interleaved. Before, 973 to 1008 ms, median 994 ms. Now, 80 to 85 ms, median 83 ms. Every run passed (claims c6, c7).

## Consequences

**Positive**

- A large build folder costs nothing at the start, and cannot make a copy too large to start.
- A build in the world no longer leaves Linux files in the host's ignored folders.
- `skip` gives a caller a way to leave out any large path, such as a folder of other repositories.

**Negative**

- A guest that reads a cache folder of the host, such as a prebuilt `target/`, finds it empty, and builds it again. A project that wants it shown lists it in `review`.
- A tag decides, and it is the build tool's: a tool that tags a folder that holds something that is not a cache hides it. `review` shows it.
- Linux and Windows are not verified: the belljar tier is macOS only. The core's rules and the composition test run on every system.

## Alternatives considered

- **Show every ignored folder, as before.** The copy grows with the build folder, and a Linux build writes into the host's ignored folders. Rejected for the measured start time.
- **Hide every ignored folder.** An ignored folder can hold what a run reads, such as a `.env` of settings or vendored files. Rejected for a tag, which a build tool writes only for a cache.
- **Refuse a large copy and ask for `skip`.** The refusal is right for what a caller must decide, but a cache needs no decision. The refusal comes after this decision, for what remains.
- **A setting for the size limit that hides the biggest folders.** A size says nothing of what a folder is for, and the same project would start with different worlds on two machines. Rejected.

---
number: 0064
title: "No sync and no forks: a kept copy is written by its guest, or by its caller between sessions, never both"
type: piece
status: Approved
date: 2026-12-08
amends: [0053, 0057, 0063]
needs: [0053, 0057, 0063]
---
# ADR 0064: No sync and no forks: a kept copy is written by its guest, or by its caller between sessions, never both

Approved by the owner on 2026-12-08, who chose one guest, no edits to the project folder during a session, and the options in this ADR.

## Context

[ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md) gave a kept copy a refresh and a publish, and forks, so that several agents could share one project. [ADR 0057](0057-the-guest-forgets-its-cache-after-a-host-change.md) kept a guest's cache right when the host changed the copy during a session: before each command the guest forgets what it cached. Both exist for two cases: more than one guest, and a person who edits the project folder while a session runs.

The scope is now one guest, and no edits to the project folder during a session. In that scope:

- Nothing needs a fork, a publish or a refresh.
- The host changes a copy during a session only through a revert. A revert can be refused while a session holds the copy's lease, which ADR 0053 already takes. Then no guest reads a copy that the host is writing.
- The forget step has no case left. It costs about 111 ms on the first command after a change (ADR 0057, measured 2026-12-07) and protects nothing that the lease does not.

The mechanisms also carry state and a race. A fork records the parent and each path it published. A publish writes into the parent while a guest may still be writing the fork. These are paid for even with one guest.

## Decision

- **No sync.** A session opens a kept copy as it was left. Its commands change the copy through its guest, and nothing takes in a change of the project folder at the session's open, during it, or after a command. `open_kept` takes no sync argument, and a session's outcome has no `sync` part.
- **No forks.** `KeptCopies::fork`, the `kept fork` command, a copy's parent and forks, and the record of which fork published each path are removed. `KeptCopies::discard` is refused with `kept_copy_busy` only while a session holds the copy's lease.
- **No refresh and no publish.** `Workspace::refresh`, `Workspace::publish`, `Changes::refresh`, `Changes::publish`, their results (`Refreshed`, `Published`), `Provenance`, and the receipt's per-command `published` and `conflicts` are removed. The `--sync` flag is removed.
- **Revert is refused with `kept_copy_busy` while a session holds the copy's lease.** Revert takes the lease for the length of its own write, so a session cannot open on the copy while it writes. This rule holds for every handle: the session's own handle and a handle opened on the copy alone. A revert between sessions works as before, and so does the bulk rule of ADR 0063: a conflict is skipped and named.
- **The lease ends with the session.** Finishing a sandbox session, once its guest is stopped, releases the lease (`Workspace::end_session`), even while the caller still holds the run or a handle to the copy. A dropped session does the same. Without this, a finished session would keep its copy locked for as long as its run lived.
- **The forget step of ADR 0057 is removed.** A copy has no stale flag, a session runs no `drop_caches`, and the test machine does not count the scripts for it. Each session boots its guest with an empty cache, and no host write reaches a mounted copy, so a guest has nothing to forget.
- **Apply, list, show, patch and branch are allowed while a session holds the copy.** They read the copy, or write the caller's folder and the copy's state beside it, and none of them writes a file the guest reads. This is ADR 0063's rule, unchanged.
- **The receipt's signed header moves to `ampoule-receipt-15`** ([ADR 0019](0019-signed-receipts.md)), because a command no longer carries `published` and `conflicts`.
- **Between sessions,** the caller lists, applies, reverts, makes a patch or a branch, and discards, as before.

### Criteria

| Criterion | How it is checked |
|---|---|
| Revert is refused with `kept_copy_busy` while a session holds the copy, and works after it finishes | Consumer test |
| A session cannot open on a copy while a revert writes it | Consumer test with two threads |
| List, show, apply, patch and branch work while a session holds the copy | Consumer test |
| A session opens a copy as it was left: a change of the project folder made after the copy was made is not in it | Consumer test |
| A revert between two sessions is seen by the second session's guest at its first read | Real-VM test |
| `kept fork`, `--sync`, and the per-command publish fields are gone from the `schema` output, which is snapshotted | CLI test and the schema snapshot |

Checked on 2026-12-08: the workspace's 528 tests pass, and the 46 real-VM tests pass on this Mac with libkrun and the image of `image/lock` (`ampoule-krun`, 31; `ampoule-cli`, 15). The real-VM test of a revert between sessions found the lease kept by a finished session while its run lived, which is the fix in the first decision bullet above. The consumer test checks it.

## Consequences

**Positive**
- Fewer moving parts: no refresh, publish, fork, provenance, stale flag or forget step, and no race between a publish and a guest that is writing.
- No extra 0.1 s on the first command after a change.
- No dependence on the image's `sh` and `/proc` for correctness.

**Negative**
- A change to the project folder made after a copy was made is not seen by the copy while it lives. It shows at apply as `workspace_changed`, or a revert takes it. This is acceptable only while the scope holds: one guest, and no edits to the project folder during a session. The plan's step 34 lists refresh at session open as the first option to add if the scope changes.
- A caller cannot revert a path while a session runs. It gets `kept_copy_busy`, and waits for the session to end or asks its agent to undo the change.
- Two agents at once are not served by one copy. Each needs a kept copy of its own, made from the project folder.
- A kept copy with the state of [ADR 0053](0053-a-kept-copy-applied-and-reverted-many-times.md)'s forks or publishes loads without its parent and its record of publishes, and becomes a copy of its own. Such copies exist only where sync was used, which was a development path, not a released one.
- **A copy made without `--keep` has no lease, so a revert of it during its session is not refused.** Its only handle is the session's own, in the caller's process, so no other caller can reach it. The guest reads it the same way as a kept copy, so this is a gap to close: the plan's step 34 lists it.

## Alternatives considered

- **Keep sync and forks behind a flag.** Rejected: two ways to do one job. The forget step, the publish race and the state stay in the code with no user.
- **Keep the forget step, and allow a revert during a session.** Rejected: ADR 0057 measured a file missing for about 3 seconds and a size cut to the old one after a change. A write that lands during a command cannot be made correct by forgetting between commands.
- **Refresh once when a session opens, without a publish.** Rejected for now: it is a sync, and the scope has none. It is the first option in the plan's step 34.
- **Invalidate each changed path in the guest before a revert during a session** (plan step 31). Deferred: it needs a field check and a measurement, and the scope does not need it.

## Open questions

- Whether the scope changes, with edits to the project folder during a session, or several guests on one project. The option is chosen in its own ADR, from the options in plan step 34.

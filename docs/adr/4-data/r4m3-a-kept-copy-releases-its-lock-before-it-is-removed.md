+++
id = "r4m3"
title = "A kept copy releases its lock before removal"
date = 2026-12-10
needs = ["cz6e", "8d5k"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "A kept layer is listed, opened, held by one session and deleted"
check = "test crates/ampoule-clone/src/layer.rs::a_kept_layer_is_listed_opened_held_by_one_session_and_deleted"

[[claims]]
id = "c2"
text = "A change made in one session is a conflict when the project changes it before the next"
check = "test crates/ampoule-clone/src/layer.rs::a_change_made_in_one_session_is_a_conflict_when_the_project_changes_it_before_the_next"
+++
# ADR r4m3: A kept copy releases its lock before removal

## Context

Deleting a kept copy (`DiskKept::delete`) takes the copy's lock file in its folder, renames the folder out of reach, and removes it. The lock is held until the function returns, so the folder is removed while the lock file is still open. Windows does not remove a folder that has an open file in it unless the file was opened with delete sharing, and the lock file is opened without it. The contract test `a_kept_copy_held_by_a_session_is_not_deleted` shows it under Wine: after the session ends, the delete fails with `DirectoryNotEmpty` (os error 145), in both the copying and the cloning subject. On macOS and Linux an open file can be unlinked, so the defect is invisible there.

## Decision

1. `delete` releases the lock once the folder is renamed out of reach, and before the folder is removed. A reader that looks for the copy by its id finds nothing from the rename on, so the lock has nothing left to protect.
2. The order is otherwise unchanged: the lock is taken, the session's lease is checked (`kept_copy_busy` if a session holds it), the folder is renamed, then removed.

## Consequences

- On Windows a kept copy with no session is deleted; a copy with a session is refused with `kept_copy_busy` as before.
- On macOS and Linux nothing changes.
- If the removal fails after the rename, the error is `WorkspaceFailed` and the renamed folder remains under its `.deleting-` name, as before.

### Criteria and what is verified

- `a_kept_copy_held_by_a_session_is_not_deleted` passes under Wine in both subjects. Before the change it failed in both, at the delete after the session ended.
- The same test passes on macOS, with the affected crates' tests.
- Not verified on real Windows. The Wine result is evidence for the Windows rule that an open file blocks removing its folder; the real behaviour is not verified.

## Alternatives considered

- **Open the lock file with delete sharing.** Rejected: the lock would then not stop a rename of the folder by another process that does not take it, and the sharing mode would have to be set in every place that takes a lock.
- **Put the lock file beside the folder, not in it.** Rejected for now: it changes where the lock lives, which is a larger change than the defect needs.

---
number: 0082
title: "A file the workspace reads while applying is opened so that a replace of it is not refused on Windows"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0080]
---
# ADR 0082: A file the workspace reads while applying is opened so that a replace of it is not refused on Windows
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

A workspace's apply reads a changed file from the copy and writes it into the project (`ampoule-clone`, `write_in_place`). The sandboxed command, or any other process, replaces a file in the copy by writing a new file and renaming it over the old one, which is how most editors and build tools save a file.

On Windows a file opened by a process can be renamed over only if that process opened it with `FILE_SHARE_DELETE`. The standard library opens a file with read and write sharing only. So while apply holds the copy's file open, the rename fails with `Access denied` (os error 5). The workspace contract test `a_file_written_while_it_is_applied_is_applied_whole_or_refused` shows it under Wine, in both the copying and the cloning subject: the writer thread's rename fails on the first round.

On macOS and Linux a rename over an open file succeeds, so the defect is invisible there.

The fault is real on Windows: the user's own editor saving a file while a workspace apply reads it would be refused the same way.

## Decision

The holders found under Wine (the probe is in the test history of this ADR's change):

- **Read by apply:** `write_in_place`'s source and `copy_shared`'s source opened without delete sharing. Fixed by decision 1 below.
- **Written by a take from the source:** `write_in_place`'s target, the copy's own file, opened for writing with no delete sharing. Decision 1a was tried for it and is dropped (below): under Wine the writer's rename is refused by any open handle, so the sharing mode could not be shown to matter.
- **A Wine limit, found by a probe:** Wine refuses a rename over a file that any handle holds open, even a handle opened with `FILE_SHARE_DELETE` (a probe opened the file with `read` and `share_mode(0x7)`, held it, and the rename was refused with "Access denied"). A rename with no handle open succeeds. Real Windows is documented to allow the rename when every open handle shares delete; this Mac cannot show it. So the contract test's writer cannot pass under Wine while apply reads the file, whatever the product does.
- **Decision on the test (5):** the writer makes one save per attempt, with no retry. A save refused while another handle holds the file is the typed outcome `PermissionDenied`, counted, and not waited out. Any other error fails the test. The assertions are unchanged: no torn file reaches the source, and each apply is applied or refused as moved.

1. `ampoule-clone`'s `sys` module opens a file that apply reads from the copy with one function, `open_shared(path)`. On Windows it opens for reading with `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE` (`0x7`); on every other system it is `File::open`. Apply's reads of the copy go through it.
1a. Dropped. A file that a take from the source writes into the copy keeps the usual open. It was tried with delete sharing, and not shown to matter: the writer's rename is refused under Wine whatever the sharing mode, so the change could not be tested and was removed (the owner's rule for a fix that cannot be shown to matter).
2. The write into the project is unchanged. A write to the project is still made by a rename of a staged file, as before.
3. A reader that shares delete may see the file replaced while it reads it. Apply already guards against that: it reads the copy's content, compares it with the change it was given, and refuses a change that moved (`ChangeMoved`), so a replaced file is not applied as if it were the one listed. The contract test checks that rule under the same race.
4. No change to the typed errors. A rename that is still refused is reported as the operating system's error, as before.

## Consequences

- On Windows, a save of a file in the copy during an apply succeeds, and apply reports the change as moved if the file changed after it was listed.
- On macOS and Linux nothing changes.
- **Untested under Wine (the owner's decision, option 1, 2026-12-10).** Decision 1 is kept. No test in this repository can show it, because Wine refuses the replace whatever the read sharing. It is a documented Windows behaviour, and its verification on real Windows is pending. No test claims to prove it.

### Criteria and what is verified

- `a_file_written_while_it_is_applied_is_applied_whole_or_refused` has no retry. Under Wine the writer's saves are refused while apply holds the file, and the test passes on the torn-file and applied-or-moved assertions. The refusal is the typed `PermissionDenied`, counted by the writer.
- The test does not fail without decision 1 under Wine: Wine refuses the replace whatever the read sharing. So decision 1 is not shown by a test here. It follows the documented Windows behaviour and is not verified on real Windows.
- The same test passes on macOS, where a replace over an open file succeeds.
- Not verified on real Windows: whether a save during an apply is accepted with delete sharing on the read.

## Alternatives considered

- **Retry the rename with a bounded wait.** Rejected: it hides a race behind a delay, and the retry count becomes a timing setting. A sharing mode states the intent.
- **Copy the file to a temporary file before reading it.** Rejected: a second copy of every changed file, for a race that the sharing mode removes.
- **Stop applying files that are open.** Rejected: the apply cannot know another process has a file open, and a user's editor should never be refused.

## Open questions

None.

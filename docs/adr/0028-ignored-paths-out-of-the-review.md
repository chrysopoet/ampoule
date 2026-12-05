---
number: 0028
title: "Ignored paths out of the review, and a review list in the policy"
type: piece
status: Approved
date: 2026-12-05
amends: [0005, 0009, 0019, 0027]
needs: [0005, 0009, 0019, 0027]
---
# ADR 0028: Ignored paths out of the review, and a review list in the policy

Approved by the owner's standing instruction of 2026-12-05 to approve ampoule's ADRs with the recommended options.

## Context

[ADR 0026](0026-one-list-of-what-comes-next.md) item 3 includes R1 of [ADR 0023](0023-less-friction-for-an-agent-loop.md): what the project's ignore rules cover (`target/`, `node_modules/`) stays in the copy for the sandbox session, but is not in the changeset shown or applied, unless the policy says so with `review = [paths]` (the owner's choice in ADR 0026). Without it, one `cargo build` in a sandbox session puts its whole build output in the review.

What the code does today (2026-12-05): a changeset lists every file the copy changed, exactly ([ADR 0005](0005-the-command-sandbox.md)), and `Workspace::apply` applies all of it.

The field check (2026-12-05): Dagger's container-use and plain git review only what git does not ignore, because review is `git diff`; Docker Sandboxes mounts the project, so a build writes its output into it with no review at all. A user reading a review expects git's rules: the review shows what `git status` would show.

## Decision

- **The rules are git's ignore files, as they were when the copy was made:** every `.gitignore` in the folder, and `.git/info/exclude`, in git's order of precedence (a deeper file over a higher one, a later line over an earlier one, `.git/info/exclude` lowest). They are read from the copy at the moment it is made, which is the project as it was, so **a command cannot hide a file by changing `.gitignore`**: its change to `.gitignore` is itself reviewed. The user's global excludes (`core.excludesFile`) are not read, so the same project gives the same review on every machine.
- **The workspace adapter reads, the core decides.** `Workspace::ignore_files` gives the ignore files' text as the copy was made; the core matches them with git's rules (`*`, `?`, `[...]`, `**`, a leading or middle `/` anchoring, a trailing `/` for a folder, `!` to re-include, and a folder ignored is never re-entered), with no dependency. A test compares its answers with `git check-ignore` on the same files.
- **`review = ["PATTERN", ...]` in the policy** names paths that are reviewed even when ignored, in the same syntax (such as `dist/` or `.env.example`). Empty by default.
- **A change that is ignored and not named in `review` is left out:** not in the changeset of the run, not applied, and discarded with the copy. The run keeps it (`Run::ignored`), for a caller that wants it. The changeset keeps its exactness for what it lists.
- **`Workspace::apply` takes the changes to apply**, and applies those that are changes of the copy; the core passes the reviewed ones. So what the user did not see is never written to the project.
- **The receipt counts what was left out:** `ignored`, the number of added, changed and deleted paths not reviewed. Its signed header becomes `ampoule-receipt-3`. The list itself is not in the receipt: a build leaves thousands of files, and the rules that left them out are the project's own.

### Criteria

| Criterion | How it is checked |
|---|---|
| The core's answer equals `git check-ignore` for every case of a table of patterns and paths | A test that runs git |
| A file under an ignored folder is not in the changeset, and not applied | A consumer test |
| A change to `.gitignore` by a command does not hide anything, and is reviewed | A consumer test |
| A `review` pattern brings an ignored path back | A consumer test |
| After `cargo build` in a sandbox session, the review holds only the files the commands changed outside the build output | Measured on a real guest with the `rust` image, recorded with ledgerbook |

**Measured** (2026-12-05, this Mac, recorded with ledgerbook as `sandbox-review`): a sandbox session of `cargo build --offline` and one edit to `src/main.rs`, in a new crate whose `.gitignore` is `/target`, on the `rust` image. The review holds 2 paths (`Cargo.lock` added, `src/main.rs` changed); 21 build files are left out and not applied. The test against git agrees on five projects of patterns, among them `!dist/` after `dist/`, `logs/*` with `!logs/.keep`, `a/**/b`, classes, and escaped spaces and `#`.

**Not verified:** Linux and Windows behaviour, as for ADR 0027.

## Consequences

**Positive**
- A sandbox session's review is what the user would see in `git status`: the code, not the build.
- What is hidden is also never applied, so hiding cannot smuggle a change into the project.

**Negative**
- A file that the project ignores and a command changes is neither reviewed nor kept, unless `review` names it.
- The receipt's form changes again; receipts of the form of ADR 0027 no longer verify.
- Changes inside `.git` are still reviewed as files (see Open questions).

## Alternatives considered

- **The `ignore` crate for matching.** Rejected: the rule is the core's to decide, and the core depends on nothing; git's rules are small enough to hold in one tested function.
- **Running `git check-ignore` on the host.** Rejected: it needs git installed and a process per run, and reads the user's global excludes.
- **Reading the rules after the commands ran.** Rejected: a command could then hide its own changes.
- **Listing every ignored path in the receipt.** Rejected: thousands of entries for a build, with nothing a reviewer acts on.

## Open questions

- **Changes inside `.git`**, as when a command commits in the copy, are reviewed as files. A changeset as a branch ([ADR 0026](0026-one-list-of-what-comes-next.md) item 13) is where they find their form.

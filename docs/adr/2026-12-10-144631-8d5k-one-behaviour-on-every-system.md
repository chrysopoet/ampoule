+++
id = "chrysopoet/ampoule/8d5k"
area = "data"
needs = ["chrysopoet/ampoule/cz6e"]

[[claim]]
id = "c1"
text = "An absolute policy path is accepted on every system"
check = "test crates/ampoule-policy/tests/policy.rs::an_absolute_policy_path_is_accepted_on_every_system"

[[claim]]
id = "c2"
text = "A relative policy path is refused on every system"
check = "test crates/ampoule-policy/tests/policy.rs::a_relative_policy_path_is_refused_on_every_system"

[[claim]]
id = "c3"
text = "A relative path is named with slashes on every system"
check = "test crates/ampoule-sandbox/src/changeset.rs::a_relative_path_is_named_with_slashes_on_every_system"

[[claim]]
id = "c4"
text = "A kept layer is listed, opened, held by one session and deleted"
check = "test crates/ampoule-clone/src/layer.rs::a_kept_layer_is_listed_opened_held_by_one_session_and_deleted"

[[claim]]
id = "c5"
text = "A change made in one session is a conflict when the project changes it before the next"
check = "test crates/ampoule-clone/src/layer.rs::a_change_made_in_one_session_is_a_conflict_when_the_project_changes_it_before_the_next"
+++
# One behaviour on every system

## Context

The compatibility principles require one behaviour on every system, so a policy file, a receipt and a workspace must mean the same on each. Five places in the product code behave differently on Windows unless a rule fixes them, or say nothing about it. Each is a decision below. The VM sandbox and the native sandboxes are Unix only ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)), so none of this is about enforcing a sandbox on Windows.

## Current State

### Policy paths are absolute on every system

- **A policy path is absolute** when it begins with `/`, when it begins with `~/` (the home folder), or when it begins with a drive letter and `:` followed by `\` or `/` (`C:\data`, `C:/data`). The rule reads the text, not the host, so it gives the same answer everywhere.
- **A relative path** (`vendor`, `./x`, `data/cache`, `C:data`) is refused as `BadGrantPath`, on every system.
- **The native sandboxes** keep their own check in `ampoule-sandbox`. This rule is the policy's reading (`expand` in `ampoule-policy`).

### A changed path is named with slashes

- **`ampoule_sandbox::relative_text` names a relative path:** its parts joined by `/`, with `.`, `..` and roots left out. It is the one place this is done.
- **It is used** for the paths of changes in the receipt (`ampoule-receipt`), the first-seen key of a copy's state and the change list (`ampoule-clone`), the refusals of an apply in the JSON output (`ampoule-cli`), and the contract test's names. A receipt is signed, so the same work gives the same receipt on every system.
- **The text a person reads** (the lines of `kept.rs` in the terminal) is not changed.

### A symbolic link is made by one function

- **`ampoule_sandbox::make_symlink(target, link)` is the one place a link is made.** On Unix it is `symlink`. On Windows it is `symlink_dir` when the target, read beside the link, is a folder, and `symlink_file` otherwise, which Windows requires.
- **The copy (`ampoule-clone`) calls it,** as the guest image's fetch did until the image was removed ([ADR kk9u](2026-12-14-231221-kk9u-the-core-chooses-a-run-s-tier-from-what-its-world-asks-for-b.md)). It keeps no copy of its own and skips no link: a system that cannot do a thing says so.
- **A system that refuses the link returns its error.** An account without the right to make a link on Windows gets the operating system's error (`PermissionDenied`), reported as the copy's failure with its own code. The product does not guess a cause from the text.
- **The test** `a_file_link_and_a_folder_link_are_made_and_read_back` makes both kinds of link and reads them back with the target as written.

### A file being applied is opened for replacement

A workspace's apply reads a changed file from the copy and writes it into the project. A sandboxed command, or any editor, replaces a file by writing a new one and renaming it over the old. On Windows a rename over a file is refused while a process holds it open without `FILE_SHARE_DELETE`, as the standard library opens it.

- **`ampoule-clone`'s `sys` module opens a file that apply reads from the copy with one function, `open_shared(path)`.** On Windows it opens for reading with `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`; on every other system it is `File::open`. All of apply's reads of the copy go through it.
- **The write into the project is a rename of a staged file.**
- **A reader that shares delete may see the file replaced while it reads.** Apply guards against that: it compares the copy's content with the change it was given, and refuses a change that moved (`ChangeMoved`). The contract test `a_file_written_while_it_is_applied_is_applied_whole_or_refused` checks that rule under the same race. Its writer makes one save per attempt with no retry, and a save refused while another handle holds the file is the typed `PermissionDenied`, counted.
- **The typed errors are the same on every system.** A rename that is still refused is the operating system's error.

### A kept copy releases its lock before removal

- **`DiskKept::delete` releases the lock once the folder is renamed out of reach, and before the folder is removed.** From the rename on, a reader that looks for the copy by its id finds nothing, so the lock has nothing left to protect. Windows does not remove a folder with an open file in it, and the lock file is open without delete sharing.
- **The order:** the lock is taken, the session's lease is checked (`kept_copy_busy` if a session holds it), the folder is renamed, then removed.
- **If the removal fails after the rename,** the error is `WorkspaceFailed` and the renamed folder remains under its `.deleting-` name.

## Consequences

- On macOS and Linux the rules match what the system does: their separator is `/`, a rename over an open file succeeds, and an open file can be unlinked.
- On Windows a policy that parses on macOS parses with the same meaning, a receipt names a file as macOS does, a copy's links are made where the account may make them (an account that may not gets a clear error), a save during an apply succeeds and apply reports the change as moved if it changed after it was listed, and a kept copy with no session is deleted.
- A Windows drive path is accepted by the policy. No sandbox on Windows enforces it.
- Not verified on real Windows: any of the above. The path, slash, link and lock rules have tests that run under Wine; the file-sharing rule has none that can show it, because Wine refuses a rename over a file that any handle holds open, even one opened with delete sharing. It follows the documented Windows behaviour. Whether an ordinary Windows account may make a link depends on developer mode or privilege, which Wine does not model.

## Alternatives considered

- **Keep `is_absolute()` and skip the tests on Windows.** It hides a real difference the principles forbid.
- **Accept only `/`-rooted paths on every system.** A Windows user could not name a drive folder, which the policy format is for.
- **Convert separators only in the tests.** The receipt would still differ between systems.
- **Copy the target's contents instead of a link.** A project's links are part of its content, and the copy would change what the command sees and what the changeset reports.
- **Keep the skipped link, and say so in the output.** A silent difference between systems.
- **Retry the rename with a bounded wait.** It hides a race behind a delay, and the retry count becomes a timing setting.
- **Copy the file to a temporary file before reading it.** A second copy of every changed file, for a race that the sharing mode removes.
- **Stop applying files that are open.** Apply cannot know another process has a file open, and a user's editor should never be refused.
- **Open the lock file with delete sharing.** The lock would then not stop a rename of the folder by another process that does not take it, and the mode would be set in every place that takes a lock.
- **Put the lock file beside the folder, not in it.** A larger change than the defect needs.

---
number: 0080
title: "A symbolic link is made by one function on every system, and a system that refuses it is an error, not a skip"
type: decision
status: Approved
date: 2026-12-10
amends: []
needs: [0005, 0079]
---
# ADR 0080: A symbolic link is made by one function on every system, and a system that refuses it is an error, not a skip
Approved by the owner's standing instruction of 2026-12-10 to approve ampoule's ADRs with the recommended options, after it was built and verified.

## Context

Packs contain symbolic links (`usr/bin/sh` to `busybox`). The unpacker and the copy made a link with `std::os::unix::fs::symlink` on Unix, and on other systems either returned `Unsupported` (the unpacker, which failed every pack with a link: `StoreFailed(Unsupported)`, about 11 tests) or returned `Ok(())` without making a link (the copy, which skipped it silently: "a link is not copied there"). The silent skip breaks the principle that a system which cannot do a thing says so.

## Decision

1. `ampoule_sandbox::make_symlink(target, link)` is the one place a link is made. On Unix it is `symlink`. On Windows it is `symlink_dir` when the target, read beside the link, is a folder, and `symlink_file` otherwise, which Windows requires.
2. Both the unpacker (`ampoule-toolchain`) and the copy (`ampoule-clone`) call it. Neither keeps its own copy, and neither skips a link.
3. A system that refuses the link returns its error. On Windows, an account without the right to make a link gets the operating system's error (`PermissionDenied`), reported as the store's or the copy's failure, with its own code. The product does not guess a cause from the text.
4. A new test, `a_file_link_and_a_folder_link_are_made_and_read_back`, makes both kinds of link and reads them back with the target as written.

## Consequences

- On macOS and Linux nothing changes.
- On Windows a pack's links are made where the account may make them. An account that may not gets a clear error instead of a pack without its links.

### Criteria and what is verified

- `a_file_link_and_a_folder_link_are_made_and_read_back`: passes on macOS. The Windows result is in the Wine run recorded with the PR.
- Not verified on real Windows. Whether an ordinary Windows account may make a link depends on developer mode or privilege, which Wine does not model.

## Alternatives considered

- **Copy the target's contents instead of a link.** Rejected: a pack's links are part of its content, and the copy would change the digest of the pack.
- **Keep the skip, and say so in the output.** Rejected: a silent difference between systems, which the compatibility principles forbid.

## Open questions

None.

### Amendment, 2026-12-10: Wine cannot make the links

The link test is compiled only on Unix. Wine reports `symlink_file` as successful, yet the link is not on disk (`symlink_metadata` and `read_link` both fail; experiment in a scratch crate, the Wine image crosscheck-wine:1). So the Windows branch of `make_symlink` is not verified by any test here, and the unpacker's link tests, which create links, are a Wine limit too. What *is* tested on every system is the rule for an absolute link (`an_absolute_path_is_one_by_the_products_rule_on_every_system`, ADR 0077), which the unpacker now uses in place of `Path::is_absolute`.

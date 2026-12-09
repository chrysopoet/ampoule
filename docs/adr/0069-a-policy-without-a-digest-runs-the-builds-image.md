---
number: 0069
title: "A policy without an image digest runs the image this build pins"
type: decision
status: Approved
date: 2026-12-09
amends: [0007, 0023]
needs: [0004, 0007, 0009, 0023, 0028, 0048]
---
# ADR 0069: A policy without an image digest runs the image this build pins

Approved by the owner's standing instruction of 2026-12-09 to approve ampoule's ADRs with the recommended options.

## Context

A policy names its guest image by digest, and `image_digest` is a required key ([ADR 0007](0007-the-sandbox-command.md)). The digest is the trust: a run clones the image and refuses it when its tree digest is not the one asked for ([ADR 0009](0009-the-image-of-a-run.md)). The build already knows the digest: `ampoule-policy` compiles in `image/lock`, whose `image-sha256` line names the `base` image of each architecture ([ADR 0004](0004-the-guest-image-is-reproducible.md)), and the default policy takes it from there ([ADR 0023](0023-the-default-policy.md)).

What repeats the digest today (checked on 2026-12-09):

- **Every saved policy.** `ampoule policy init` writes `image_digest = "<the lock's digest>"` into the workspace's `policy.toml` ([ADR 0048](0048-a-policy-for-each-workspace.md)). When the image is rebuilt, every saved policy names an image the new build neither has nor fetches ([ADR 0028](0028-the-image-fetched-on-first-use.md) fetches only the lock's), and the run stops with `sandbox_unavailable` until the user edits the line.
- **The documentation.** The policy crate's README showed the digest; the change of ADR 0065 had to edit it.
- **Another product.** A product that wrote its own policy text, or kept the digest in a test or a measurement, edited it on each rebuild, as an earlier rebuild showed (`d7417931…` to `3d009f59…`).
- **A library caller** must fill `PolicyFile::image_digest`. It can take `base_image_digest(arch)`, but nothing says that it should, and a hand-written digest goes stale the same way.

ampoule is distributed through its repository alone, cloned and built (the organisation's distribution decision of 2026-12-08); another product uses it by a path dependency or a git tag. Either names one commit, and so one `image/lock`: the lock a build was made with is already pinned by the dependency.

How others pin a guest or container image, checked on 2026-12-09:

| Tool | How the image is named | What a rebuild costs the user |
|---|---|---|
| Docker, Compose | A tag (a mutable name) or `@sha256:` digest | A digest is edited by hand or by a bot (Renovate) |
| Dev containers | Features by tag; `devcontainer-lock.json` beside the config records each resolved `@sha256:` and its integrity; `devcontainer upgrade` rewrites it | One command, one file per project |
| Nix flakes | `flake.lock` pins every input by hash; a flake used as an input brings its own lock | Bumping the input, the dependency itself |
| Kata Containers | The release's packaged `configuration.toml` names the guest kernel and image it ships, under `/opt/kata/share`, and says not to edit it | Nothing: the image follows the installed release |
| Firecracker | The caller gives kernel and root file system paths | All of it is the caller's |

Not verified: how Firecracker-based products (such as Lima templates) update their images; no measurement was made of them.

## Decision

- **`image_digest` is optional in a policy.** Absent, the run's image is the `base` image this build's `image/lock` pins for the machine's architecture. Present, it pins that image, as before, for a caller that wants a fixed one.
- **The digest stays the trust.** An absent key is resolved to the lock's digest when the policy is checked (`Policy::from_file`), so the request, the check of the clone, the fetch and the receipt all carry the full digest as before. Nothing names an image by a mutable name. An architecture whose lock pins no image refuses a policy without the key with `sandbox_unsupported`, as the default policy does.
- **Written policies follow the build.** `policy init` and `default_text` write `image_digest` as a comment, with the digest this build pins, so a saved policy survives a rebuilt image. `default_file` leaves it absent.
- **One place for the digest in this repository:** `image/lock`. A test fails when any other file outside `docs/adr/` (whose ADRs record history) holds the base digest.
- **A policy that names an image this build does not pin,** when the machine does not have it, is `sandbox_unavailable` as before, and its message says that the policy names it and which one this build pins.
- **Another product** composes a run with no digest: it leaves `image_digest` out of its policy text, or takes `default_file`, and moves to a new image by moving its dependency on ampoule.

| Interface | Change |
|---|---|
| `PolicyFile::image_digest` | `Option<String>`; `None` is the build's image |
| `ampoule_policy::resolve_image_digest(pinned, arch)` | The digest a policy runs: the one it names, else the lock's for `arch`, else `sandbox_unsupported` |
| `Policy::image_digest` | Still a `String`: always the full digest |
| The policy's schema | `image_digest` no longer required |

### Criteria

| Criterion | Shown by |
|---|---|
| A policy without `image_digest` runs on the lock's base image, and the receipt names that digest | A unit test of `Policy::from_file`; the real-VM CLI test of a workspace policy |
| The text `policy init` writes holds no live `image_digest` line | A test of `ampoule-policy` and of the CLI |
| Another product composes a run naming no digest | A consumer test that parses a policy without the key and gets the lock's digest; the real-VM library tests no longer set it |
| A rebuilt lock reaches the library with no other edit in this repository | A test that no file outside `image/lock` and `docs/adr/` holds the base digest |
| An architecture with no pinned image refuses a policy without the key | A unit test of `resolve_image_digest` with an architecture the lock lacks: `sandbox_unsupported` |

## Consequences

**Positive**
- A rebuilt image costs no edit outside `image/lock`, in this repository, in a user's saved policies, or in another product that does not pin on purpose.
- The policy a user reads is shorter by a 64-digit line that meant nothing to them.

**Negative**
- A saved policy without the key runs a different image after ampoule is rebuilt. That is the point, and the receipt names the image each run used; a user who wants an image fixed writes the key.
- The schema can no longer tell whether a policy runs on this machine: the key's absence is refused at run time on an architecture with no pinned image, which the schema cannot see.
- This is a breaking change of the library (`PolicyFile::image_digest` is an `Option`), allowed while ampoule is not public (chrysopoet principle 0006).

## Alternatives considered

- **A named channel** (such as `image = "base"` or `stable`), resolved from an index on the network. The trust would move from a digest to whoever publishes the channel, a run would need the network and a sign-in while the repository is private, and nothing is gained over the lock the build already has. Rejected.
- **A version in the policy** (such as `image = "base@2026-12-08"`), mapped to a digest by a table in the build. The table is the lock under another name, and the user still edits the policy at each rebuild. Rejected.
- **A lock file beside each policy,** written and upgraded by a command, as dev containers do. It keeps a user's image fixed until they upgrade, but every project then edits a file per rebuild, which is the cost this step removes; a user who wants that writes `image_digest`. Rejected.
- **Keep the key required, and have `policy init` write the build's digest** (today). Every rebuild breaks every saved policy. Rejected.
- **Re-pin the digest in a saved policy when the image is rebuilt.** ampoule would rewrite a file the user owns, and a pinned digest would no longer mean pinned. Rejected.

## Open questions

- Whether the receipt says that the digest came from the build rather than from the policy. The receipt names the policy's source and the digest; nothing needs the difference yet.

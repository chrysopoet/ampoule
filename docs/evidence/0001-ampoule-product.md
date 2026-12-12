# Evidence for ADR 0001: ampoule: sandboxes for commands and engines

The decisions are in [ADR 0001](../adr/0001-ampoule-product.md). The figures that support them are here. Each was taken with ledgerbook on the developer's Mac, release builds, unless it says otherwise. Each section starts with the date its figures were taken where a source records it; the others are dated by the decision they support.

## 2026-12-13: Costs of the VM sandbox

- **Boot until the agent answers:** median 153 ms (132 to 201), against the 250 ms criterion. Measured with the `boot` example of `ampoule-krun`, 20 runs after 2 warm-up runs.
- **Sessions:** one `vm run` of `true` has a median of 231 ms, a session of one command 234 ms, a session of ten commands 240 ms, and ten `vm run`s 2,177 ms. Ten commands in one session cost one boot plus 0.7 ms each: about nine times less than ten runs. Measured with `sandbox-session`, 10 runs, a small workspace.
- **Relay and clone:** the relay request and the clone with its changeset are measured in [the evidence of ADR 0003](0003-the-command-sandbox-against-its-criteria.md), and the workspace reads in [the evidence of ADR 0004](0004-a-workspace-read-by-several-threads.md).

## 2026-12-08: Layer over clone

Time to start a world, in milliseconds, by number of entries in the workspace:

| Entries | Clone | Layer |
|---|---|---|
| 10,000 | 811 | 310 |
| 100,000 | 5,624 | 246 |
| 1,000,000 | 73,753 | 258 |

The layer's start does not grow with the workspace. Reading 100,000 small files takes 3,237 ms on the host, 17,760 ms through the layer and 22,850 ms through a clone; DAX made no difference.

## 2026-12-13: Image

- **Base image:** 12 MB, 377 entries, from Wolfi's packages. Debian slim was rejected at about six times that size.
- **Stamp:** `sandbox run -- true` with the Rust image took 526 ms median when the image was hashed on every run, and 368 ms with the stamp.
- **Packs:** with no pack, a session takes 210 to 221 ms; with both packs (Node, Go), 247 ms, which is +26 ms within the noise. The first build of a pack adds 132 ms.

## 2026-12-08: Git

On a copy of 30,587 files: `kept show` 412 ms, `kept patch` 529 ms (+117 ms), `kept branch` 678 ms (+266 ms).

## 2026-12-08: Kept copies

Listing the pending changes of a large kept copy takes about 0.1 s.

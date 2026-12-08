---
number: 0063
title: "A read-only share lets the guest keep a folder's listing, so a folder listed again costs no request"
type: decision
status: Approved
date: 2026-12-08
amends: [0056]
needs: [0056, 0062]
---
# ADR 0063: A read-only share lets the guest keep a folder's listing, so a folder listed again costs no request

## Context

After [ADR 0062](0062-a-read-only-share-reports-the-host-mode-and-owner.md), `find` over 100,000 entries of the workspace took 730 ms with the guest's caches dropped and still 580 ms straight after, against 170 ms on the host. Counted in the file server (2026-12-08), a second listing sends the same requests as the first: about 5,000 `readdirplus` for the 1,000 folders, each read again from the host. The guest's kernel keeps a FUSE folder's listing only when the server opens the folder with `FOPEN_CACHE_DIR`, and libkrun never does.

## Decision

- **A read-only share opens a folder with `FOPEN_CACHE_DIR` and `FOPEN_KEEP_CACHE`.** The guest keeps the folder's listing in its page cache and lists it again from there. The kernel drops the listing when the folder's attributes, refreshed after the attribute timeout (5 s), show it changed.
- **A read-write share is unchanged.**
- **The change is a sixth patch to the pinned libkrun** (`libkrun/read-only-share-caches-folders.patch`, build `1.19.8-ampoule.6`).

## Consequences

**Positive**
- Measured on the pinned builds before and after (`file-read-cachedir`, five runs each, same machine, spreads do not overlap): `find` over 100,000 entries listed again 580 → 130 ms, faster than the same `find` on the host (170 ms); the first listing is unchanged (730 ms).

**Negative**
- A file added or removed on the host is listed in the guest when the folder's attributes are next refreshed, at most the attribute timeout later: seen on 2026-12-08 about 3.5 s after the change, against 1.5 s without this change. A status of the file itself was already cached for as long ([ADR 0056](0056-a-world-without-a-copy.md) shares the workspace live). Tested: a file the host adds is listed within the timeout.
- A sixth patch to carry until libkrun has it, and a new build name, so each machine builds libkrun again (`libkrun/build`).

## Alternatives considered

- **Refuse `opendir` too, as `open` is ([ADR 0059](0059-a-read-only-share-is-read-without-open.md)).** It would save one `opendir` and one `releasedir` per folder, 2,000 of the remaining requests, but the server would have to list a folder without a handle; measured, the bare share with folders cached already lists in 180 ms, so the gain left is small.
- **Longer attribute and entry timeouts on the read-only share.** They would make a change on the host take longer to show, for every file, and the measurements show no request left that they would save in a listing.

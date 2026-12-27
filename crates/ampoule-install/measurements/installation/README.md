# Installation

## Can installers share a session?

Keep separate sessions for independent plans. Even with identical empty host
lists the second command could read the first command's private marker in
10 of 10 shared trials and 0 of 10 separate ones. Both pack digests matched
in every trial. A correct output digest cannot establish isolation.

Build `cargo build --offline --release -p ampoule-install --example install-pair`
and the release runner from the same revision. Set `PAIR_RUNNER` to an
absolute path to its copy signed with the Belljar hypervisor entitlement.
Set `PAIR_HOME` to an isolated home with the 2026.12.22 aarch64 userland
pack and root lock. The test uses an in-memory secret store. Check both
`separate` and `shared` modes, then require `negative` to fail at
`unexpected cross-plan read`. Run the adjacent `install-pair.toml` with
Ledgerbook. No registry access is needed.

Batch `20261227T101918-c6c0` uses two synthetic 8 MiB packs. The sum of
preparing and opening, executing, finishing and applying, and keeping two
images took a median 218 ms separately and 197 ms shared. The sum excludes
workspace registration, fixture setup, verification and teardown.

For comparison, project archive `20261227T071828-db9f` measured a median
73 ms for an empty install world and 4708 ms for the complete CPython
3.13.18 installation including release discovery. In `20261227T072020-59cc`
the pinned guest download and verification took 1288 ms including startup,
and with unpacking in guest temporary storage 2379 ms. Installing to the
workspace through apply took 3569 ms, followed by median paired image
publication of 248 ms. Different destinations and work prevent isolating
write-back by subtracting those medians. These archive values describe a
specific network and release. The offline fixture times finish and apply
directly but does not establish a saving for the full installer.

Measure installing and preparing packs using the local fixtures described in the driver comments. Verify the resulting tools before comparing times.

From the package root, check the Rust targets with `cargo check --offline --example install --example packs`.

## First userland install

Use the repository root on Apple silicon. Set `TMPDIR` to case-sensitive
scratch and `APK_CACHE` to a directory with the pinned aarch64 files from
Wolfi, named NAME-VERSION.apk. Use the union of PACKAGES and BOOT in
Potion's potion-apk pins. The bootstrap writer verifies each file.
Set `APK_RUNNER` to a scratch copy of the release runner signed with
`crates/ampoule-belljar/hypervisor.entitlements`. Set `APK_DIGEST` to
the independently pinned userland digest in first-userland.toml.

```sh
cargo build --locked --offline --release -p ampoule-install --example first-userland
spec=crates/ampoule-install/measurements/installation/first-userland.toml
ledgerbook spec check "$spec"
ledgerbook spec run "$spec"
ledgerbook summary --measurement ampoule-first-userland --batch last --require-completed
```

Each run gets an empty home and store. The guest has no network grants.
The driver rejects duplicate or missing host reads and an unexpected pack
digest. Host bytes are local archive bytes. Potion's earlier
`potion-first-install` used Docker, network fetches and userland 2026.12.15,
so elapsed times and total network traffic cannot be compared directly.

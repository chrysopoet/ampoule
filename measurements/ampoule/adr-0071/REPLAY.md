# Where the historical VM charge and write time went

This reproduces the retired libkrun experiment. Current Ampoule uses Belljar.
The measurements give no reason to change a current runtime setting.

## Write

Ledgerbook batch `20261227T020129-4f34` ran three interleaved pairs with
`steps.toml`. Every guest agreed with the host's SHA-256 both before and
after dropping caches. All six temporary files survived the seven-second wait.

| Median | Original library | Two-second sweep |
|---|---:|---:|
| Wait for idle and inspect dirty memory | 3042 ms | 6051 ms |
| Write 1 GiB | 11996 ms | 11972 ms |
| Charged after the write | 2169.2 MiB | 1128.9 MiB |
| Dirty VM objects then | 1123.2 MiB | 1123.3 MiB |

The harness waits three seconds between readings until the charge changes by
less than 4 MiB. The first sweep can change the charge before the second
reading, adding one wait. The observed settling ranges were 3028–3223 and
6051–6055 ms. This accounts for the historical three-second difference.
The write ranges overlap. The replay cannot assign individual events to the
older runs. The checked interval includes the one-second pause, inspection,
file search and host hash. The fixed seven-second sleep is outside the timers.

## Build

Ledgerbook batch `20261227T020634-bddd` completed three interleaved pairs
on the rebuilt agent. Each build compiled the same vendored workspace.

| Median (range) | Two seconds | One second |
|---|---:|---:|
| Sampled peak charge, MiB | 2418.5 (2413.3–2713.5) | 2293.2 (2142.8–2295.7) |
| Build time, s | 59.897 (59.324–59.901) | 59.280 (58.388–59.961) |

Halving the interval lowered the median sampled peak by 125.3 MiB. It
still exceeded the 2048 MiB guest ceiling by 245.2 MiB, which includes
the runner itself. Build times overlap. These trials cannot establish
a small time penalty or a speed gain. The two-second library was installed
previously and the one-second library was built locally from the pinned
source, so build environments can differ.

In the first two-second trial the runner was charged 2413.3 MiB, its dirty
objects held 1963.1 MiB and the next charge was 2417.1 MiB. In the first
one-second trial the charge moved from 2293.2 to 1610.8 MiB while reading
the dirty objects. Subtracting these sequential readings cannot reliably
assign bytes to the device mappings.

The direct control in batch `20261227T021412-3027` sampled 32 sweeps in
each of two more builds. At the largest observed pre-sweep charge in each
run, the charge fell from 2480.6 to 1893.0 MiB and from 2433.6 to 1944.3
MiB across the remap itself. Repeated host mapping charges can therefore
account for the excess at these points. The guest can run during the
remap. These readings neither count unique pages nor reconstruct the
exact peak of a different trial.

## Reproduce

Use two disposable directories on an Apple Silicon Mac with libkrunfw 5.
Export the longer one as `REPLAY` and a short socket directory as `TMPDIR`.
Keep the latter below 64 bytes. Use separate Git archives in the first
directory, without modifying installed runtimes.

| Subdirectory | Revision |
|---|---|
| ampoule/src | b7dbb6f |
| sequester/src | 4bd6dce |
| workroom/src | 31d7390 |

Build the release runner as in `write-spec.toml` and sign it as
`$REPLAY/runner`. Use the same binary for both libraries. The archived
runner honors `AMPOULE_LIBKRUN`. Setting it to a nonexistent file must
fail at load time. Copy this directory's main.rs to `harness/main.rs`
and use this harness/Cargo.toml with `CARGO_TARGET_DIR=$REPLAY/target`.

```toml
[package]
name = "vm-memory"
version = "0.1.0"
edition = "2021"
[[bin]]
name = "vm-memory"
path = "main.rs"
[dependencies]
libc = "0.2"
tempfile = "3"
ampoule-sandbox = { path = "../ampoule/src/crates/ampoule-sandbox" }
ampoule-vm = { path = "../ampoule/src/crates/ampoule-vm" }
ampoule-data = { path = "../ampoule/src/crates/ampoule-data" }
ampoule-testkit = { path = "../ampoule/src/crates/ampoule-testkit" }
ampoule-policy = { path = "../ampoule/src/crates/ampoule-policy" }
```

Build with `cargo build --offline --release` in harness. Check the original
e781b385f299 image and both installed library paths against `steps.toml`.
Run `ledgerbook spec check steps.toml` then `ledgerbook spec run steps.toml`.

For the build comparison use the following additional preparation.

1. In sequester/src run `cargo vendor --locked --offline` and use its source
   replacement in .cargo/config.toml. The guest runs the offline test build
   with a fresh target in the workspace.
2. Use the archive's ampoule-toolchain Store::ensure with HttpDownload and
   ErofsWriter for the built-in aarch64 Rust 1.100.1 and GCC 16.2.0 packs.
   Put them under `$REPLAY/home/.chrysopoet/ampoule/toolchains`.
3. Copy the original write image. The locked base packages match the build
   image. Replace usr/bin/ampoule-agent with the historical agent built in
   release mode for aarch64-unknown-linux-musl. The pinned image release
   was unavailable. The local cross-build retained debug information.
   Use the archive's image/digest to name the parent of rootfs and make
   `$REPLAY/build-image` a symlink to that absolute parent. Record the
   actual digest in peak.toml.
4. In the archived guest-memory-charged-once.patch change only
   DROP_HOST_MAPPINGS_EVERY from two seconds to one. The resulting SHA-256
   is `d5eed0b813c1cb9d09f4fbdd81da39fdfef8630b9672f633fd1afaac9f18dfeb`.
   Update the matching libkrun/lock digest and name the build replay-1s.
   Unset CARGO_TARGET_DIR and run `AMPOULE_LIBKRUN_DIR=$REPLAY/lib libkrun/build`.
   All 13 macOS memory tests must pass.
5. Check and run peak.toml through Ledgerbook. Idle recovery is outside
   this comparison. The dirty-object reading is sequential, so inspect the
   following charge to see how much it moved while sampling.
6. For the direct control restore the original two-second patch and replace
   the worker's single `vmm.drop_host_mappings();` line in it with
   `include!(env!("REPLAY_PROBE"));`, retaining its indentation and patch
   prefix. The new digest is
   `3c4d53cb709b13553a49296a350534fc8c5cf7fcfb84a53fb707d62d2abec945`.
   Set that digest and build name replay-probe in libkrun/lock. Export
   REPLAY_PROBE as the absolute path of sweep.rs.inc. Repeat the library build
   and tests, then check and run sweep.toml. The harness selects the pair
   with the highest starting charge from the datagrams it receives through
   the build. The last fraction of a sampling interval can be missed.

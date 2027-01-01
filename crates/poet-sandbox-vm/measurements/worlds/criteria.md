# Guest Rust checks on Apple silicon

The compiler and linker are Potion packs. All three checks ran on macOS
with the release runner signed locally and a disposable project and home.

| Ledgerbook batch | Check | Result |
|---|---|---|
| `20261227T022058-4997` | Carboy library tests | All 11 passed in each of five cold pairs. Median guest 1765 ms (1726–1771), host 3212 ms (2999–3543). |
| `20261227T022151-279e` | Exact ordered changes | 100/100 matched all paths and kinds. An extra file failed the predicate. |
| `20261227T022556-34cc` | Literal marker scan | 100/100 fixed responses left no marker in the paused snapshot or read-only image. The reflecting control exposed the marker. |

The guest met the limit of 125% of host elapsed time for this workspace.
The host builds for macOS and the guest for Linux, with different linkers,
filesystems and target directories. This cannot identify a general speed
advantage. The changeset check repeats one fixture with a rename, new
directory, file and link, a modification and a transient file.

## Secret boundary

Only the host relay and a local stand-in know the synthetic value to begin
with. The stand-in verifies the substituted header before replying. A guest
client built inside Ampoule holds the response while waiting for input.
The signed test uses the runner's loopback adapter and Belljar's snapshot
interface directly. This lets it capture the state at that wait without
adding an inspection interface to the production runner. The world has a
single immutable disk and no write layer.

The scan checks for a contiguous byte sequence at the pause. It cannot
exclude transient, transformed or fragmented copies. A server trusted to
receive the credential can send it back. The reflecting control detects
that case, so the unrestricted criterion in ADR cz6e remains unmet.

## Repeat

Export AC as an absolute scratch directory with a short TMPDIR. Use
`$AC/project` for the Cargo.toml, Cargo.lock and crates of Carboy 182da39.
Run `cargo vendor --locked --offline` there and put its source replacement
in .cargo/config.toml. Use Rust 1.100.1 on the host. Put the release CLI,
cell, confine and signed Belljar runner under `$AC/bin`.

Use `$AC/isolated` as the CLI home. Preinstall the following images under
its .chrysopoet/ampoule/toolchains. Pin the base in root.lock and the
other two beside the policy in `$AC/policy.lock`.

| Pack | Version | Digest |
|---|---|---|
| userland base | 2026.12.22 | `33d2a2546b84e10b553c3888619c3ba0195f913d2732950fe0ed735e0cdd0c88` |
| userland linker | 2026.12.21 | `0bd6b0e4bf50427a964cb0019b3defb5bbc01333a80315bd2915426e2c7a2b03` |
| rust | 1.100.1 | `b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7` |

Use this policy.toml in AC.

```toml
memory_mib = 8192
cpus = 14
toolchains = ["rust@1.100.1", "userland@2026.12.21"]
```

Check the guest compiler version and confirm a command exiting 7 reports 7.
Run the command in criteria-changes.toml with an extra `touch extra`
and check the exact predicate rejects it. For the relay fixture, from
the Ampoule root with an empty client directory run

```sh
cp crates/ampoule-vm/measurements/worlds/client.rs "$AC/client/"
HOME="$AC/isolated" "$AC/bin/ampoule" --json vm run --init \
  --workspace "$AC/client" --policy "$AC/policy.toml" --apply -- \
  sh -c 'rustc --edition 2021 -O -C target-feature=+crt-static client.rs -o probe'
cargo test --release --offline --locked --lib -p ampoule-belljar --no-run
```

Copy the reported test executable to `$AC/bin/canary`, sign it with
`codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements "$AC/bin/canary"`
and run both controls in separate worlds with

```sh
POET_SANDBOX_TEST_CLIENT="$AC/client" "$AC/bin/canary" --ignored --test-threads=1 runner::canary
```

Require both tests to pass. Use `ledgerbook spec check` then
`ledgerbook spec run` on each criteria TOML file. The signed test only
uses a loopback stand-in. Keep real credentials out of these fixtures.

## Revalidating a grant

Use the same signed binary and client. Run `ledgerbook spec check` and
`ledgerbook spec run` with `crates/ampoule-vm/measurements/worlds/wake.toml`.
The guest pauses with a placeholder before connecting. Its parent supports
a boundary with no allowed endpoints. Expired and narrowed bindings must
skip the launch callback. The authorized clone receives a fresh local relay.
The fixture checks the entire reply returned by the guest and the signed
receipt assembled from the relay decisions. It checks the paused memory
and image for a literal synthetic marker. Transient child memory and
transformed values are outside this check.

Each trial first times a no-op clone through exit. It then times admission,
relay setup and a second clone through the one checked reply and exit.
The latter is an upper bound on first response and can benefit from the
earlier clone. Both timings exclude snapshot creation and receipt signing.
For 100 completed runs report the 95th sorted observation for each metric.

## Link-time optimization

On Apple silicon with the signed Belljar runner, set
`POET_SANDBOX_TEST_ROOT_IMAGE` to the cached 2026.12.22 userland pack.img
(`33d2a2546b84e10b553c3888619c3ba0195f913d2732950fe0ed735e0cdd0c88`).
Run from the workspace root with the runner built.

```sh
cargo test --locked --offline -p ampoule-belljar --test machine \
  the_guest_links_slim_lto_objects_across_translation_units -- --ignored --exact
```

Both cc and c++ compiled two slim objects in the Linux guest. Linking
without the plugin failed with the expected diagnostic for each driver.
Both optimized executables returned the expected result. This checks
the GCC plugin path only. It makes no claim about speed, inlining,
cross-language linking or other toolchains.

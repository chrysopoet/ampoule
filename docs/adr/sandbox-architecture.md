+++
id = "chrysopoet/sandbox/sandbox-architecture"
area = "product"

[[claim]]
id = "c1"
text = "The policy network section is parsed and validated by poet-proxy, rejecting oversized hostnames and invalid bindings before querying the secret store."
check = "test crates/poet-sandbox-policy/tests/policy.rs::the_network_section_is_the_one_poet_proxy_reads_and_refuses"

[[claim]]
id = "c2"
text = "The receipt boundary log chains each network decision in order and fails verification at the first altered index."
check = "test crates/poet-sandbox-receipt/tests/receipt.rs::a_changed_decision_fails_the_receipts_check_at_its_index"

[[claim]]
id = "c3"
text = "Wire frames and policy files pass deterministic property tests with exact parser-to-schema equivalence and zero panics on random input."
check = "test crates/poet-sandbox-policy/tests/properties.rs::the_schema_accepts_exactly_the_files_the_product_accepts"

[[claim]]
id = "c4"
text = "Policy paths, relative receipt paths, symlinks, shared-read applies, and kept-layer lifecycle behave consistently across operating systems."
check = "test crates/poet-sandbox/src/changeset.rs::a_relative_path_is_named_with_slashes_on_every_system"

[[claim]]
id = "c5"
text = "A typed channel over a granted host socket delivers whole ordered frames without interleaving, enforces limits, and supports cancellation."
check = "test crates/poet-sandbox-channel/tests/channel.rs::messages_arrive_whole_and_in_order_both_ways"

[[claim]]
id = "c6"
text = "Install worlds run toolchain plans restricted to exact declared hosts, apply writes only on exit 0, and clean up temporary workspaces."
check = "test crates/poet-sandbox-install/tests/network.rs::each_potion_plan_reaches_its_own_hosts_and_no_other"

[[claim]]
id = "c7"
text = "Native App Sandbox confinement isolates concurrent profiles into empty containers sharing the helper pool."
check = "test crates/poet-sandbox-appsandbox/tests/confinement.rs::many_programs_of_many_profiles_start_and_stop_together_and_share_the_pools_containers"
+++

# Sandbox Architecture, Policy, Receipts, Channels, and Cross-Platform Contracts

## Current State

`poet-sandbox` confines untrusted commands and host-native engines behind one default-deny policy format, one signed receipt format, and a clean ports-and-adapters Rust workspace:

- **Two sandbox modes:**
  - **VM sandbox (`poet-sandbox run` / `poet-sandbox vm`):** runs commands inside a kernel-less `poet-vm` process VM rooted in the userland pack over a copy-on-write workspace layer. Writes return as a reviewable changeset; outbound network traffic passes through the host-side `poet-proxy` egress relay with placeholder secret substitution; verified on macOS Apple silicon (Linux and Windows return `sandbox_unsupported` until their hypervisor adapters exist).
  - **Native sandbox (`poet-sandbox native`):** confines host processes that need GPU or in-place files using macOS App Sandbox or Linux Landlock + seccomp.
- **Default-deny policy and secrets (`poet-sandbox-policy`, `poet-proxy`):** every folder grant, host, port, socket, and secret binding must be declared explicitly; default policy grants only the workspace read-write and denies all egress. `hosts` and `[[secrets]]` are parsed and validated directly by `poet-proxy-toml` before querying the system secret store (Keychain on macOS). Secret placeholders are substituted in outbound `Authorization` headers only for exact bound hosts and never written to policies or receipts; responses are not filtered, so secrets must only be bound to trusted hosts.
- **Signed receipts (`poet-sandbox-receipt`, `poet-seal`):** every sandbox run emits a receipt containing the effective policy, packs, seeds, start checks, changeset, and a hash-chained boundary log of every network decision sealed and signed with a per-user hybrid Ed25519 + ML-DSA-65 key. Verification checks the chain before the signature so tampered decisions report `receipt_log_broken` at the first differing index.
- **Cross-platform consistency:** policy paths accept Unix `/`, `~/`, and Windows drive roots uniformly across OSes; receipt and changeset paths always serialize with `/` separators via `poet_sandbox::relative_text`; symlinks use one helper (`make_symlink`); apply opens copied files with delete sharing on Windows (`open_shared`) and checks `ChangeMoved`; kept copies rename before releasing locks and deleting.
- **Composable caller interfaces:**
  - Any external agent harness runs whole inside the guest via read-only folder grants, granted loopback ports (for local models), or relay hosts (for remote APIs), with no harness-specific code in `poet-sandbox`.
  - `poet-sandbox-channel` provides ordered, length-delimited, cancellable, Nagle-disabled byte framing (`poet-sandbox-wire` frames, 1–16 MiB cap, `0600` host Unix sockets) over granted host sockets.
  - `poet-sandbox-install` runs toolchain installer plans in isolated VM worlds restricted strictly to exact declared hostnames (no wildcards), placing the overlay on the caller's filesystem for case-sensitivity parity, applying writes only on exit 0, and deleting temporary `poet-workspace` workspaces on every exit path.
- **Testing & safety boundaries:** `unsafe` is restricted strictly to platform adapters (`poet-sandbox-clone`, `poet-sandbox-upper`, `poet-sandbox-keychain`, `poet-sandbox-engine`). Deterministic `proptest` suites validate `poet-sandbox-wire` and `poet-sandbox-policy` (including exact JSON Schema parity), `poet-sandbox-testkit` runs shared `Workspace`, `Machine`, and `Egress` contracts, and platform-specific checks return `sandbox_unsupported` before request validation rather than skipping at runtime.

## Rationale & Trade-offs

- **Separate VM and native sandboxes under one policy/receipt:** untrusted agent commands require hardware VM isolation and copy-on-write review, whereas host inference engines require native GPU access; unifying policy, refusals, and receipts avoids duplicated trust models.
- **Single-source network parsing (`poet-proxy-toml`) and hash-chained logs (`poet-seal`):** delegating network parsing prevents schema/parser drift (such as 254+ char hostnames), and chaining network decisions pinpoints tampering by index rather than failing only on an opaque signature mismatch.
- **Fixed-seed property tests over unbounded fuzzing in CI:** guarantees fast (<10 s), deterministic local and CI runs on stable Rust, at the trade-off of exploring fewer novel inputs than a continuous nightly fuzzer.
- **No harness logic inside `poet-sandbox`:** keeping harnesses as ordinary guest programs avoids coupling `poet-sandbox` to any specific agent's release cycle or tool-routing completeness.

## Verification

- `c1`–`c2`: `crates/poet-sandbox-policy/tests/policy.rs` and `crates/poet-sandbox-receipt/tests/receipt.rs` verify `poet-proxy` policy validation, secret-store gating, and hash-chained receipt verification.
- `c3`: `crates/poet-sandbox-policy/tests/properties.rs` and `crates/poet-sandbox-wire/tests/properties.rs` verify zero-panic decoding and exact schema/parser equivalence.
- `c4`: `crates/poet-sandbox/src/changeset.rs`, `crates/poet-sandbox-policy/tests/policy.rs`, and `crates/poet-sandbox-clone/src/layer/` verify cross-platform path, symlink, and kept-layer invariants.
- `c5`–`c7`: `crates/poet-sandbox-channel/tests/channel.rs`, `crates/poet-sandbox-install/tests/network.rs`, and `crates/poet-sandbox-appsandbox/tests/confinement.rs` verify socket framing, host-restricted install worlds, and App Sandbox confinement.

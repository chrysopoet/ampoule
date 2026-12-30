+++
id = "chrysopoet/ampoule/p34v"
area = "quality"
needs = ["chrysopoet/ampoule/cz6e"]

[[claim]]
id = "c1"
text = "Every generated request and response decodes to itself"
check = "test crates/ampoule-wire/tests/properties.rs::every_request_decodes_to_itself"

[[claim]]
id = "c2"
text = "Random bytes as frames never make the decoder panic"
check = "test crates/ampoule-wire/tests/properties.rs::random_bytes_as_frames_never_make_the_decoder_panic"

[[claim]]
id = "c3"
text = "A frame longer than the limit is refused, whatever follows"
check = "test crates/ampoule-wire/tests/properties.rs::a_frame_longer_than_the_limit_is_refused_whatever_follows"

[[claim]]
id = "c4"
text = "Random text never makes the policy parser panic"
check = "test crates/ampoule-policy/tests/properties.rs::random_text_never_makes_the_parser_panic"

[[claim]]
id = "c5"
text = "The schema and the parser accept exactly the same files"
check = "test crates/ampoule-policy/tests/properties.rs::the_schema_accepts_exactly_the_files_the_product_accepts"
+++
# How the sandbox is tested

## Context

[ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md) sets criteria for the sandboxes and requires fuzz tests of the two parsers that read untrusted input: the `ampoule-wire` decoder, which reads what a guest sends, and the policy parser, which reads a TOML file. The testing principles add property-based tests for parsers and validators, and require every test to be deterministic and in a group.

- A coverage-guided fuzzer (`cargo-fuzz`) needs a nightly toolchain and a runner of its own, and runs until it is stopped. The machine has a stable toolchain only.
- The VM sandbox is Unix only, and the native sandboxes run on macOS and Linux. Windows is checked under Wine, where a test that needs a sandbox, a shell program or a base image cannot run. The policy's default image is pinned for each architecture, and none is pinned for Windows.
- The `Egress` port has a fake and a relay but, unlike `Workspace` and `Machine`, no contract that both pass.

## Current State

### Property tests of the parsers

- **`proptest` 1.x is a dev-dependency** of `ampoule-wire` and `ampoule-policy`, without its default features (no forking, no timeouts, no files of failures). It is never a normal dependency.
- **Every property test has a fixed seed and a fixed number of cases,** so a run gives the same inputs every time. A failure prints the shrunk input, which becomes an example test when it is fixed.
- **They are in the CI group and the local 5-minute group,** with the other unit tests, and together they take less than ten seconds on the developer's Mac.
- **The wire decoder:**
  - every generated request and response decodes to itself after it is encoded;
  - a payload that decodes to a message is the payload that message encodes to, so no two byte strings mean the same message;
  - random frames, and valid frames with bytes changed, cut short or added, never make the decoder panic: each gives a message or one of its errors;
  - a frame whose length is over `MAX_FRAME` is refused, whatever follows it.
- **The policy parser:**
  - random text, and valid files with a line removed, repeated or changed, never make `parse` panic;
  - a generated valid policy is parsed into the values it was made from;
  - documents generated near the schema (keys left out, keys added, values of the wrong kind, values outside an enumeration) are accepted by `parse` exactly when the `schema` document accepts them, checked by a JSON Schema validator (`jsonschema`, already a dev-dependency of the command).
- **The schema says what the parser says.** Host names have the pattern of `Host::new`'s rule. A guest path is canonical: one or more `/` and a name, with no name empty, `.` or `..` (`is_guest_path`, enforced by the core's `World::validate`). `memory_mib` has the maximum of `u32`. A grant's folder is absolute or starts with `~/`, as a pattern.

### The Egress contract and the cost criteria

- **`ampoule-testkit` has `egress_contract!`,** which the fake relay and `ampoule-relay` both pass:
  - a relay with no requests closes with no decisions;
  - an allowed host is answered and recorded as allowed, with its path and no query;
  - a host that is not allowed gets `403` with `egress_denied` and is recorded as denied;
  - what `decisions` says while open is what `close` returns;
  - an egress that cannot listen fails with `egress_failed`.
- **The cases send plain HTTP to the relay's Unix socket,** as the guest's forwarder does, so they run on Unix. `FakeEgress` listens on a Unix socket of its own, answers each request with the core's decision, records it, and contacts no host. `ampoule-relay` is tested against a stand-in host on the machine.
- **The costs are measured through the product,** and the criteria are: a boot until the agent answers in 250 ms median at most, a request through the relay in 2 ms median at most, and a clone with its changeset in 100 ms at most.
- **The relay does not poll.** Its listener blocks in `accept`, and `close` wakes it with a connection of its own, which is not served. A failed accept waits 5 ms before it tries again.
- **The Rust pack criteria** ([ADR cz6e](2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)) compare cold cargo test with the host at a 25% slowdown limit, check the exact changeset in 100 runs and scan a paused guest and disk in 100 runs. The guest compiler uses the userland linker. A fixed response and a reflected synthetic value test both outcomes. An allowed server can return a credential to the guest. The scan covers one instant and cannot establish the unrestricted secrecy criterion. See [the controls and results](../../crates/ampoule-vm/measurements/worlds/criteria.md).

### Tests that need a Unix sandbox are Unix only

- **A test that needs a Unix sandbox or a Unix program is compiled only on Unix** (`#[cfg(unix)]`), and still runs on macOS and Linux. They are the `ampoule-cli` tests of the `toolchain`, `vm`, `native` and policy modules that need one; the `vm_run`, `grant_disks` and `toolchains` modules of `ampoule-consumer`; the policy tests that need a base image, the test that compares ignore rules with `git`, and the Landlock policy test. The `git` test also needs `git` in the cross-system image, which is the owner's to change.
- **A sandbox answers its platform before it checks the request.** `AppSandbox::start` (macOS only) and `Landlock::start` (Linux only) return `sandbox_unsupported` before `request.validate()`, and the refusal names the sandbox and its platform.
- **The refusal is tested on every system.** The `off_unix` module in `crates/ampoule-cli/tests/cli.rs` runs on Windows: a `vm` command and a `toolchain` command each refuse with `sandbox_unsupported` and say why, and their JSON matches the schema. A policy whose architecture has no base image is refused with `sandbox_unsupported` there too.
- **A runtime skip is never used,** and no image is pinned for a system that cannot boot it.

## Consequences

**Positive**
- Both parsers of untrusted input are checked on thousands of inputs on every run, with the same inputs each time, and a key added to the policy's schema and not to the parser (or the reverse) fails a test.
- All three ports have a contract that their fakes and their adapters pass, and a relay request is not held by a poll.

**Negative**
- A fixed seed explores the same inputs every run, so it finds less than a fuzzer that keeps running.
- Two dev-dependencies more for the policy crate (`proptest`, `jsonschema`), and one for the wire crate.
- The fake relay is a real socket server: more code in the testkit, and Unix only.
- Windows behaviour of the sandboxes is not verified: only the refusals run there. A Windows regression in a Unix-only test can pass unnoticed, and Windows test totals drop by the gated tests, so they are not evidence of Windows passing. The schema's agreement with the parser is checked on Unix only.

## Alternatives considered

- **`cargo-fuzz`.** Better at finding deep bugs, but it needs a nightly toolchain and runs until stopped, so it fits no time-limited group without its own decision.
- **A random seed for each run.** A test could fail on one run and pass on the next. Rejected: tests are deterministic.
- **A small generator of our own.** It would not shrink a failing input, and it is code to keep. Rejected.
- **A contract that sends no requests.** It would leave the relay's answers and decisions outside the contract.
- **Timings in the run's output.** It changes the output's shape for a measurement only. Rejected.
- **Polling with a shorter sleep.** Still a delay on every request, and a busy thread.
- **Run the Unix tests under Wine with a Windows shell program, or port the fake VM to Windows.** It would test another program, or only the fake, and prove nothing about ampoule.
- **Skip the failing tests with a runtime check.** It hides the decision and reads as a pass.
- **Pin a base image for Windows, or install `git` in the Windows image.** The image would boot nothing there, which is a false promise; the second is a tool change for the owner.
- **Keep the request check before the platform check.** It reports a program problem for a platform problem.

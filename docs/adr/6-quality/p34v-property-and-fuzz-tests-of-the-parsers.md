+++
id = "p34v"
title = "Property and fuzz tests of the parsers"
date = 2026-12-05
needs = ["cz6e"]
amends = []
supersedes = []

[[claims]]
id = "c1"
text = "Every generated request and response decodes to itself"
check = "test crates/ampoule-wire/tests/properties.rs::every_request_decodes_to_itself"

[[claims]]
id = "c2"
text = "Random bytes as frames never make the decoder panic"
check = "test crates/ampoule-wire/tests/properties.rs::random_bytes_as_frames_never_make_the_decoder_panic"

[[claims]]
id = "c3"
text = "A frame longer than the limit is refused, whatever follows"
check = "test crates/ampoule-wire/tests/properties.rs::a_frame_longer_than_the_limit_is_refused_whatever_follows"

[[claims]]
id = "c4"
text = "Random text never makes the policy parser panic"
check = "test crates/ampoule-policy/tests/properties.rs::random_text_never_makes_the_parser_panic"

[[claims]]
id = "c5"
text = "The schema and the parser accept exactly the same files"
check = "test crates/ampoule-policy/tests/properties.rs::the_schema_accepts_exactly_the_files_the_product_accepts"
+++
# ADR p34v: Property and fuzz tests of the parsers

## Context

[ADR cz6e](../1-product/cz6e-ampoule-product.md) requires fuzz tests of the two parsers that read untrusted input: the `ampoule-wire` decoder, which reads what a guest sends, and the policy parser, which [ADR cz6e](../1-product/cz6e-ampoule-product.md) made a TOML file read by `ampoule-policy`. The testing principles add property-based tests for parsers and validators, and require every test to be deterministic and in a group. Neither parser has such tests: the decoder has example tests, and the policy's agreement with its schema is checked on six samples by hand, not by a schema validator.

A coverage-guided fuzzer (`cargo-fuzz`) needs a nightly toolchain and a runner of its own, and runs until it is stopped. The machine has a stable toolchain only.

## Decision

- **`proptest` 1.x is a dev-dependency** of `ampoule-wire` and `ampoule-policy`, without its default features (no forking, no timeouts, no files of failures). It is never a normal dependency.
- **Every property test has a fixed seed and a fixed number of cases,** so a run gives the same inputs every time and the tests are deterministic. A failure prints the shrunk input, which becomes an example test when it is fixed.
- **They are in the CI group and the local 5-minute group,** with the other unit tests. Together they must take less than ten seconds.

### The wire decoder

- **Round trip:** every generated request and response, of every kind, is decoded to itself after it is encoded.
- **One encoding for each message:** a payload that decodes to a message is the payload that message encodes to. So no two byte strings mean the same message.
- **Random input:** random frames, and valid frames with bytes changed, cut short or added, never make the decoder panic. Each gives a message or one of its errors.
- **Lengths:** a frame whose length is over `MAX_FRAME` is refused, whatever follows it.

### The policy parser

- **Random text never makes `parse` panic,** and neither do valid files with a line removed, repeated or changed.
- **The schema and the parser agree:** documents generated near the schema (keys left out, keys added, values of the wrong kind, values outside an enumeration) are written as TOML. Each one is accepted by `parse` exactly when the `schema` document accepts it, checked by a JSON Schema validator (`jsonschema`, already a dev-dependency of the command). This replaces the six samples.
- **Valid files mean what they say:** a generated valid policy is parsed into the values it was made from.

### What the agreement found, fixed with it

The schema accepted four kinds of file that the product refuses. Each is fixed in the same change:

- **Host names** had no pattern. The schema now has the pattern of `Host::new`'s rule, and a property checks that the two accept the same names.
- **A guest path** such as `/`, `/a/..` or `//x` matched the schema's pattern. The rule is now one that a pattern can state, and the core's `World::validate` is stricter to match: a guest path is canonical, one or more `/` and a name, with no name empty, `.` or `..` (`is_guest_path`). A path such as `//x` or `/a/` was accepted before and is refused now. It could not have worked: the guest reports the mount as `/x` or `/a`, which the start checks would not have found equal to the grant.
- **`memory_mib`** had no maximum. It is now `u32`'s.
- **A grant's folder** had its rule (absolute, or starting with `~/`) in its description only. It is now a pattern.

### Criteria

- The tests above exist and pass, in under ten seconds for the two crates together on the developer's Mac.
- The dependency test still shows `proptest` and `jsonschema` only as dev-dependencies.

## Consequences

**Positive**
- Both parsers of untrusted input are checked on thousands of inputs on every test run, with the same inputs each time.
- The schema of the policy is checked against the parser by a validator, so a key added to one and not the other fails a test.

**Negative**
- A fixed seed explores the same inputs every run, so it finds less than a fuzzer that keeps running.
- Two dev-dependencies more for the policy crate (`proptest`, `jsonschema`), and one for the wire crate.

## Alternatives considered

- **`cargo-fuzz`.** Coverage-guided, and better at finding deep bugs. Rejected for now: it needs a nightly toolchain, and it runs until stopped, so it fits no time-limited group without its own decision.
- **A random seed for each run.** It explores more over time, but a test could fail on one run and pass on the next. Rejected: tests are deterministic.
- **A small generator of our own.** No dependency, but it would not shrink a failing input, and it is code to keep. Rejected.

# ampoule-policy

The sandbox policy file, in TOML ([ADR 0009](../../docs/adr/0009-the-sandbox-command.md)). It reads the file, checks it against the sandbox's rules, and says what a run is given. Any product that reads the same file uses this crate, so the rules live in one place.

## The file

```toml
image_digest = "5900da95511b521bad13c03d76569b7235e15b4223abc073df6fccd2dd7ed3b9"
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io"]   # top-level keys come before the tables

[[grants]]
host = "~/vendor"       # absolute, or starting with ~/
guest = "/vendor"       # canonical, with no name . or ..; not /work, which is the workspace
access = "ro"           # or "rw"

[[secrets]]
name = "CRATES_TOKEN"   # its value is not in this file; the caller gives it
hosts = ["crates.io"]   # must be allowed hosts
```

`image_digest`, `memory_mib` and `cpus` are required. Nothing is granted by default. An unknown key is refused.

## Interface

| Item | Is |
|---|---|
| `parse(text)` | Reads the TOML. A syntax error, an unknown key or a wrong kind of value is `policy_invalid`, with the place |
| `Policy::from_file(file, &Context)` | Checks the file and gives the grants, the network rules and the sizes. A secret with no value is `secret_missing` |
| `Context` | `home` (for `~/`) and `secret`, a function that gives a secret's value. The crate reads neither the environment nor a file |
| `schema()` | The JSON Schema of the file. Its properties are the keys `parse` reads, and it refuses the others |

## Tests

`tests/policy.rs` checks what the file means, each refusal, that no secret value is printed, and that the schema describes exactly the keys the parser reads.

`tests/properties.rs` ([ADR 0012](../../docs/adr/0012-property-and-fuzz-tests-of-the-parsers.md)) checks, with a fixed seed, that the schema accepts exactly the files the product accepts (parse, `Policy::from_file`, then the core's `World::validate`), validated by `jsonschema`, for files whose other rules hold: folders that exist, secrets that have values and are bound to allowed hosts, and guest paths used once. It also checks that the schema's patterns for a guest path and a host name are the core's rules, that random and altered text never makes `parse` panic, and that a valid file means the values it was made from.

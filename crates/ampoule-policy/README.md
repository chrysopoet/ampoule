# ampoule-policy

The sandbox policy file, in TOML ([ADR 0007](../../docs/adr/0007-the-sandbox-command.md)). It reads the file, checks it against the sandbox's rules, and says what a run is given. Any product that reads the same file uses this crate, so the rules live in one place.

## The file

```toml
image_digest = "6bb1708c881430a96b72c28e83e2186b0bdfaa80a77feea3477d816b7ef44b1e"
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io", "*.github.com"]   # top-level keys come before the tables; `*.` allows every host under a name (ADR 0031)
review = ["dist/"]      # reviewed and applied even though .gitignore covers it (ADR 0022)
toolchains = ["node@26.14.0", "go@1.27.4"]   # packs from the catalog, mounted read-only (ADR 0027)
ports = ["127.0.0.1:11434"]   # a host loopback port the guest reaches at its own 127.0.0.1 (ADR 0030)
# proxy_port = 3128          # the guest's proxy port, 27631 when absent; no entry of ports may be it (ADR 0033)

[[sockets]]
path = "~/.local/run/db.sock"   # a host Unix socket, absolute or under ~/ (ADR 0047)
port = 7000             # the guest reaches it at its own 127.0.0.1:7000; not 0, the proxy port or a taken port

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
| `Policy::from_file(file, &Context)` | Checks the file and gives the grants, the network rules, the sizes and the `review` patterns. A secret with no value is `secret_missing`; an empty `review` pattern, or one of more than one line, is `policy_invalid` |
| `Context` | `home` (for `~/`) and `secret`, a function that gives a secret's value. The crate reads neither the environment nor a file |
| `default_file(arch, processors)` | The default policy ([ADR 0023](../../docs/adr/0023-the-default-policy.md)): the workspace alone, no host, no secret, the `base` image this build's `image/lock` pins for `arch`, 2048 MiB and half the processors (1 to 8). An architecture with no pinned base is `sandbox_unsupported` |
| `Source::find(given, standard_input, workspace_file)` | Which policy a run reads ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)): a file given, then standard input when it carries one, then the workspace's file when it is there, then the default. `lock` gives the lock beside a file, `name` the word the receipt says |
| `default_text(arch, processors)` | The default policy as a file for a person to edit, every other field a comment; `parse` reads it as `default_file` |
| `text_with_toolchains(arch, processors, detected)` | The same text with `toolchains` naming the detected packs, each with the file that showed it ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md)) |
| `detect(folder, catalog, arch)`, `Detected` | The toolchains a project uses, from its marker files (`Cargo.toml` or `rust-toolchain.toml`, `package.json`, `go.mod`): the project's pin when the catalog has it, else the catalog's newest, and a pin the catalog lacks ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md)); a Rust project also brings `gcc`, its linker ([ADR 0052](../../docs/adr/0052-rust-brings-its-linker.md)) |
| `base_image_digest(arch)` | The digest of the `base` image the lock pins for `arch` |
| `base_image_asset(arch)` | The archive of that image the lock pins (URL and SHA-256), which a run fetches when the machine has no image ([ADR 0028](../../docs/adr/0028-the-image-fetched-on-first-use.md)) |
| `schema()` | The JSON Schema of the file. Its properties are the keys `parse` reads, and it refuses the others |

## Tests

`tests/policy.rs` checks what the file means, each refusal, that no secret value is printed, and that the schema describes exactly the keys the parser reads.

`tests/properties.rs` ([ADR 0010](../../docs/adr/0010-property-and-fuzz-tests-of-the-parsers.md)) checks, with a fixed seed, that the schema accepts exactly the files the product accepts (parse, `Policy::from_file`, then the core's `World::validate`), validated by `jsonschema`, for files whose other rules hold: folders that exist, secrets that have values and are bound to allowed hosts, and guest paths used once. It also checks that the schema's patterns for a guest path and a host name are the core's rules, that random and altered text never makes `parse` panic, and that a valid file means the values it was made from.

# ampoule-policy

The sandbox policy file, in TOML ([ADR 0007](../../docs/adr/0007-the-sandbox-command.md)). It reads the file, checks it against the sandbox's rules, and says what a run is given. Any product that reads the same file uses this crate, so the rules live in one place.

## The file

```toml
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io", "*.github.com"]   # top-level keys come before the tables; `*.` allows every host under a name (ADR 0031)
review = ["dist/"]      # reviewed and applied even though .gitignore covers it (ADR 0022)
toolchains = ["node@26.14.0", "go@1.27.4"]   # packs from the catalog, mounted read-only (ADR 0027)
ports = ["127.0.0.1:11434"]   # a host loopback port the guest reaches at its own 127.0.0.1 (ADR 0030)
# proxy_port = 3128          # the guest's proxy port, 27631 when absent; no entry of ports may be it (ADR 0033)
# image_digest = "<64 hex digits>"   # a fixed image; absent, the base image this build pins (ADR 0069)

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

`memory_mib` and `cpus` are required. Without `image_digest` a run gets the `base` image this build's `image/lock` pins for the machine's architecture, so a saved policy follows a rebuilt image; `image_digest` fixes one ([ADR 0069](../../docs/adr/0069-a-policy-without-a-digest-runs-the-builds-image.md)). Nothing is granted by default. An unknown key is refused.

## Interface

| Item | Is |
|---|---|
| `parse(text)` | Reads the TOML. A syntax error, an unknown key or a wrong kind of value is `policy_invalid`, with the place |
| `Policy::from_file(file, &Context)` | Checks the file and gives the grants, the network rules, the sizes and the `review` patterns. A secret with no value is `secret_missing`; an empty `review` pattern, or one of more than one line, is `policy_invalid` |
| `Context` | `home` (for `~/`) and `secret`, a function that gives a secret's value. The crate reads neither the environment nor a file |
| `default_file(arch, processors)` | The default policy ([ADR 0023](../../docs/adr/0023-the-default-policy.md)): the workspace alone, no host, no secret, no `image_digest`, so the `base` image this build's `image/lock` pins for `arch`, 2048 MiB and half the processors (1 to 8). An architecture with no pinned base is `sandbox_unsupported` |
| `Source::find(given, standard_input, workspace_file)` | Which policy a run reads ([ADR 0048](../../docs/adr/0048-a-policy-for-each-workspace.md)): a file given, then standard input when it carries one, then the workspace's file when it is there, then the default. `lock` gives the lock beside a file, `name` the word the receipt says |
| `default_text(arch, processors)` | The default policy as a file for a person to edit, every other field a comment; `parse` reads it as `default_file` |
| `proposed_text(arch, processors, proposal)` | The same text with `toolchains` naming the proposal's packs, each with the file that showed it ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md)), and its hosts and git token written commented out, each with what showed it, so none is allowed until the user removes its `#` ([ADR 0067](../../docs/adr/0067-the-first-policy-proposes-registry-and-git-hosts.md)) |
| `propose(folder, catalog, arch)`, `Proposal`, `ProposedHost`, `HostReason`, `ProposedSecret`, `GIT_TOKEN` | What a first policy proposes ([ADR 0067](../../docs/adr/0067-the-first-policy-proposes-registry-and-git-hosts.md)): the detected toolchains, the registry hosts of each (`rust`: `index.crates.io`, `static.crates.io`; `node`: `registry.npmjs.org`; `go`: `proxy.golang.org`, `sum.golang.org`), the host of the git remote, and `GIT_TOKEN` bound to it |
| `git_remote(folder)`, `remote_of_config(text)`, `GitRemote::parse(url)`, `Transport` | The project's git remote: `origin`, else the first, from `.git/config`, a `.git` file's `gitdir:` or a worktree's `commondir`; any URL form git takes, with its host checked by the core's rule, the HTTPS form of an SSH or `git://` remote, and a port the relay does not carry. A user name or password is never kept, and nothing outside a safe set of characters is |
| `detect(folder, catalog, arch)`, `Detected` | The toolchains a project uses, as potion's `needs` reads them from the project's files ([ADR 0074](../../docs/adr/0074-a-projects-toolchains-read-by-potion.md)): the project's pin when the catalog has it, else the catalog's newest, and a pin the catalog lacks ([ADR 0051](../../docs/adr/0051-a-workspace-policy-from-the-projects-toolchains.md)); a Rust project also brings `gcc`, its linker ([ADR 0052](../../docs/adr/0052-rust-brings-its-linker.md)) |
| `base_image_digest(arch)` | The digest of the `base` image the lock pins for `arch` |
| `resolve_image_digest(pinned, arch)` | The digest a policy runs: the one it names, else the lock's for `arch`, else `sandbox_unsupported` ([ADR 0069](../../docs/adr/0069-a-policy-without-a-digest-runs-the-builds-image.md)). `Policy::from_file` uses it, so `Policy::image_digest` is always the full digest |
| `base_image_asset(arch)` | The archive of that image the lock pins (URL and SHA-256), which a run fetches when the machine has no image ([ADR 0028](../../docs/adr/0028-the-image-fetched-on-first-use.md)) |
| `schema()` | The JSON Schema of the file. Its properties are the keys `parse` reads, and it refuses the others |

## Tests

`tests/policy.rs` checks what the file means, each refusal, that no secret value is printed, and that the schema describes exactly the keys the parser reads.

`tests/remote_properties.rs` checks, the same way, that random and altered remotes and configurations never panic or end a comment in the policy, and that a remote's user name and password never reach its result or the policy ([ADR 0067](../../docs/adr/0067-the-first-policy-proposes-registry-and-git-hosts.md)).

`tests/properties.rs` ([ADR 0010](../../docs/adr/0010-property-and-fuzz-tests-of-the-parsers.md)) checks, with a fixed seed, that the schema accepts exactly the files the product accepts (parse, `Policy::from_file`, then the core's `World::validate`), validated by `jsonschema`, for files whose other rules hold: folders that exist, secrets that have values and are bound to allowed hosts, and guest paths used once. It also checks that the schema's patterns for a guest path and a host name are the core's rules, that random and altered text never makes `parse` panic, and that a valid file means the values it was made from.

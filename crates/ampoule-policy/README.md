# ampoule-policy

The sandbox policy file, in TOML ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)). It reads the file, checks it against the sandbox's rules, and says what a run is given. Any product that reads the same file uses this crate, so the rules live in one place.

It depends on the core [`ampoule-sandbox`](../ampoule-sandbox/README.md), [`ampoule-potion`](../ampoule-potion/README.md) (a pack's reference and its lock), potion, and [spile](https://github.com/chrysopoet/spile)'s `spile-toml`, which reads the network section.

## The file

```toml
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io", "*.github.com"]   # top-level keys come before the tables; `*.` allows every host under a name
review = ["dist/"]      # reviewed and applied even though .gitignore covers it
toolchains = ["node@26.14.0", "go@1.27.4"]   # packs potion builds, mounted read-only; locked beside this file
ports = ["127.0.0.1:11434"]   # a host loopback port the guest reaches at its own 127.0.0.1
# proxy_port = 3128          # the guest's proxy port, 27631 when absent; no entry of ports may be it
# image_digest = "<64 hex digits>"   # a fixed image; absent, the base image this build pins

[[sockets]]
path = "~/.local/run/db.sock"   # a host Unix socket, absolute or under ~/
port = 7000             # the guest reaches it at its own 127.0.0.1:7000; not 0, the proxy port or a taken port

[[grants]]
host = "~/vendor"       # absolute, or starting with ~/
guest = "/vendor"       # canonical, with no name . or ..; not /work, which is the workspace
access = "ro"           # or "rw"

[[secrets]]
name = "CRATES_TOKEN"   # its value is not in this file; the caller gives it
hosts = ["crates.io"]   # must be allowed hosts
```

The network section, `hosts` and `[[secrets]]`, is spile's: its format, its parser and its schema are `spile-toml`'s, and this crate passes it on unchanged. `parse` takes the two keys from the file with `spile_toml::take` and reads the rest itself.

`memory_mib` and `cpus` are required. Without `image_digest` a run gets the `base` image this build's `image/lock` pins for the machine's architecture, so a saved policy follows a rebuilt image; `image_digest` fixes one. Nothing is granted by default. An unknown key is refused.

## Interface

| Item | Is |
|---|---|
| `parse(text)` | Reads the TOML. A syntax error, an unknown key or a wrong kind of value is `policy_invalid`, with the place. The network section is checked here by spile, after the other keys' shape: its shape is `Syntax`, naming the key, and its rules `BadHost`, `BadSecretName` or `BindingOutsideHosts`. `PolicyFile::network` holds the section spile read |
| `Policy::from_file(file, &Context)` | Checks the file and gives the grants, the network rules, the sizes and the `review` patterns. It asks for the value of each secret of the section, already checked, and gives the values to the section's `into_rules`. A secret with no value is `secret_missing`, one that cannot be read or is empty is `policy_invalid`; an empty `review` pattern, or one of more than one line, is `policy_invalid` |
| `Context` | `home` (for `~/`) and `secret`, a function that gives a secret's value. The crate reads neither the environment nor a file |
| `default_file(arch, processors)` | The default policy: the workspace alone, no host, no secret, no `image_digest`, so the `base` image this build's `image/lock` pins for `arch`, 2048 MiB and half the processors (1 to 8). An architecture with no pinned base is `sandbox_unsupported` |
| `Source::find(given, standard_input, workspace_file)` | Which policy a run reads: a file given, then standard input when it carries one, then the workspace's file when it is there, then the default. `lock` gives the lock beside a file, `name` the word the receipt says |
| `default_text(arch, processors)` | The default policy as a file for a person to edit, every other field a comment; `parse` reads it as `default_file` |
| `proposed_text(arch, processors, proposal)` | The same text with `toolchains` naming the proposal's packs, each with the file that showed it, and its hosts and git token written commented out, each with what showed it, so none is allowed until the user removes its `#` |
| `propose(folder)`, `Proposal`, `ProposedHost`, `HostReason`, `ProposedSecret`, `GIT_TOKEN` | What a first policy proposes: the detected toolchains, the registry hosts of each (`rust`: `index.crates.io`, `static.crates.io`; `node`: `registry.npmjs.org`; `go`: `proxy.golang.org`, `sum.golang.org`; `python`: `pypi.org`, `files.pythonhosted.org`), the host of the git remote, and `GIT_TOKEN` bound to it |
| `git_remote(folder)`, `remote_of_config(text)`, `GitRemote::parse(url)`, `Transport` | The project's git remote: `origin`, else the first, from `.git/config`, a `.git` file's `gitdir:` or a worktree's `commondir`; any URL form git takes, with its host checked by the core's rule, the HTTPS form of an SSH or `git://` remote, and a port the relay does not carry. A user name or password is never kept, and nothing outside a safe set of characters is |
| `detect(folder)`, `Detected`, `DEFAULT_VERSIONS` | The toolchains a project uses, as potion's `needs` reads them from the project's files: the project's exact pin, else the kind's default version; a Rust project also brings the `userland`, whose C compiler it links with |
| `base_image_digest(arch)` | The digest of the `base` image the lock pins for `arch` |
| `resolve_image_digest(pinned, arch)` | The digest a policy runs: the one it names, else the lock's for `arch`, else `sandbox_unsupported`. `Policy::from_file` uses it, so `Policy::image_digest` is always the full digest |
| `base_image_asset(arch)` | The archive of that image the lock pins (URL and SHA-256), which a run fetches when the machine has no image |
| `schema()` | The JSON Schema of the file. Its properties are the keys `parse` reads, and it refuses the others; `hosts` and `secrets` are the properties of `spile_toml::schema()` |

## Tests

`tests/policy.rs` checks what the file means, each refusal, that no secret value is printed, and that the schema describes exactly the keys the parser reads. It checks that the network section is the one `spile_toml::parse` reads, refused with the same identity, that the secret store is never asked about a secret the section refuses, and that a host name of more than 253 characters is refused by the schema and the parser alike.

`tests/remote_properties.rs` checks, the same way, that random and altered remotes and configurations never panic or end a comment in the policy, and that a remote's user name and password never reach its result or the policy.

`tests/properties.rs` ([ADR p34v](../../docs/adr/2026-12-05-114052-p34v-how-the-sandbox-is-tested.md)) checks, with a fixed seed, that the schema accepts exactly the files the product accepts (parse, `Policy::from_file`, then the core's `World::validate`), validated by `jsonschema`, for files whose other rules hold: folders that exist, secrets that have values and are bound to allowed hosts, and guest paths used once. It also checks that the schema's patterns for a guest path and a host name are the core's rules, that random and altered text never makes `parse` panic, and that a valid file means the values it was made from.

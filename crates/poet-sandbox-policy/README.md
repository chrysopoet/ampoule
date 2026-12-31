# poet-sandbox-policy

## Reviewing denied access

Keep one `feedback::Session` per trusted session and policy revision. Pass
an observed denied read or host request to `review`. It checks explicit
`skip` rules including ancestors, or the absence of a matching `hosts` rule.
It can also stage a push or publication even when the host is allowed.
Review the entire typed action, including its destination and immutable
content ID. Only approval and a second current check call the host adapter.
Cancellation consumes the offer too. No saved rule or guest mount changes.

The host supplies live session identity, monotonic ticks and a fresh policy
revision. Return `None` if cancelled, revoked or uncertain. Use canonical
project paths, resolve regular files without following links and enforce
the exact reviewed operation at dispatch. Do not treat a host approval as
permission for private addresses, redirects, credentials or other ports.
Use a fixed secure transport and bind the actual bytes to the content ID.
This synchronous library does not transport requests or stop a send after
dispatch. Its one-use history lasts only as long as the session object.
After 256 offers the session refuses further requests. Each path or ID
is limited to 1024 bytes of simple ASCII components. Use nonzero lowercase
hex identifiers, 40 or 64 digits for commits and 64 for artifacts.

## Project preflight

Before a build, call `preflight::check` with the project, parsed policy,
lock path and two read-only lookups. The first checks the clean guest PATH
for a command in the exact locked pack for this architecture. The second
reports whether this build needs a particular default registry host. Use
`None` if inventory or cache evidence is missing or stale. Use `Some(false)`
for a host only when the build can proceed without it.

An exact project version wins over a different configured version. For
unpinned projects the configured version takes precedence over the default.
The report distinguishes absent selections, unlocked packs, unknown images,
missing commands and denied or unknown registries. A denied entry names
only the specific required host outside the current rules. Git remotes,
custom registries and project-specific build tools need separate review.
This check neither writes locks nor installs packs, reads secret values or
changes grants. Normal policy validation and image verification still apply.

The signed CLI fixture `a_locked_registry_build_records_an_unlisted_host_refusal`
checks Rust and linker commands in a clean guest, exercises both registry
hosts and an unlisted control, then cleans and rebuilds with frozen inputs,
offline mode and an unusable proxy.

### Launching a compiled program in a guest

With Rust 1.100.1, run `cargo build --frozen` and launch the binary as a
separate command. In the signed offline test
`offline_cargo_and_direct_launch_use_the_same_binary`, the guest also runs
the binary from a child started by `cargo test --frozen --test child`.

On the same two-CPU guest, `cargo run --frozen` compiled the local dependency
and program but failed to start the program with OS error 11. A cached build
and `-j1` gave the same result. `poet-vm` refuses `execve` while the calling
process has more than one thread. The test reproduces this refusal with
one parked worker and replaces the process successfully after joining it.
This explains how a launch can fail even with a valid binary. The test
does not observe Cargo's internal threads directly.

The sandbox policy file, in TOML ([ADR cz6e](../../docs/adr/sandbox-architecture.md)). It reads the file, checks it against the sandbox's rules, and says what a run is given. Any product that reads the same file uses this crate, so the rules live in one place.

It depends on the core [`poet-sandbox`](../poet-sandbox/README.md), [`poet-sandbox-packs`](../poet-sandbox-packs/README.md) (toolchain packs, references, and locks), and [poet-proxy](https://github.com/chrysopoet/proxy)'s `poet-proxy-toml`, which reads the network section.

## The file

```toml
memory_mib = 512
cpus = 2
hosts = ["crates.io", "static.crates.io", "*.github.com"]   # top-level keys come before the tables; `*.` allows every host under a name
review = ["dist/"]      # reviewed and applied even though .gitignore covers it
skip_ignored = false    # true hides ignored inputs except review paths. Explicit skip wins.
skip = ["repos/"]       # never shown to the guest: not packed into its world, so a folder too large for it costs nothing
toolchains = ["node@26.14.0", "go@1.27.4"]   # packs poet-sandbox-packs builds, mounted read-only; locked beside this file
ports = ["127.0.0.1:11434"]   # a host loopback port the guest reaches at its own 127.0.0.1
# proxy_port = 3128          # the guest's proxy port, 27631 when absent; no entry of ports may be it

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

The network section, `hosts` and `[[secrets]]`, is `poet-proxy`'s: its format, its parser and its schema are `poet-proxy-toml`'s, and this crate passes it on unchanged. `parse` takes the two keys from the file with `poet_proxy_toml::split` and reads the rest itself.

`memory_mib` and `cpus` are required. A policy names no image: every world roots in `poet-sandbox-packs`'s userland pack. Nothing is granted by default. An unknown key is refused.

## Interface

| Item | Is |
|---|---|
| `parse(text)` | Reads the TOML. A syntax error, an unknown key or a wrong kind of value is `policy_invalid`, with the place. The network section is checked here by `poet-proxy`, after the other keys' shape: its shape is `Syntax`, naming the key, and its rules `BadHost`, `BadSecretName` or `BindingOutsideHosts`. `PolicyFile::network` holds the section `poet-proxy` read |
| `Policy::from_file(file, &Context)` | Checks the file and gives the grants, the network rules, the sizes and the `review` and `skip` patterns. It asks for the value of each secret of the section, already checked, and gives the values to the section's `into_rules`. A secret with no value is `secret_missing`, one that cannot be read or is empty is `policy_invalid`; an empty `review` or `skip` pattern, or one of more than one line, is `policy_invalid` |
| `Context` | `home` (for `~/`) and `secret`, a function that gives a secret's value. The crate reads neither the environment nor a file |
| `default_file(processors)` | The default policy: the workspace alone, no host, no secret, 2048 MiB and half the processors (1 to 8) |
| `Source::find(given, standard_input, workspace_file)` | Which policy a run reads: a file given, then standard input when it carries one, then the workspace's file when it is there, then the default. `lock` gives the lock beside a file, `name` the word the receipt says |
| `default_text(processors)` | The default policy as a file for a person to edit, every other field a comment; `parse` reads it as `default_file` |
| `proposed_text(processors, proposal)` | The same text with `toolchains` naming the proposal's packs, each with the file that showed it, and its hosts and git token written commented out, each with what showed it, so none is allowed until the user removes its `#` |
| `propose(folder)`, `Proposal`, `ProposedHost`, `HostReason`, `ProposedSecret`, `GIT_TOKEN` | What a first policy proposes: the detected toolchains, the registry hosts of each (`rust`: `index.crates.io`, `static.crates.io`; `node`: `registry.npmjs.org`; `go`: `proxy.golang.org`, `sum.golang.org`; `python`: `pypi.org`, `files.pythonhosted.org`), the host of the git remote, `GIT_TOKEN` bound to it, and the read-only folders of the project's Cargo path dependencies (`grants`, with `grants_left_out`) |
| `cargo_grants(folder)`, `CargoGrants`, `ProposedGrant` | The folders outside a Rust project that its Cargo path dependencies need, found by reading `Cargo.toml` files as text (the project's, its members', and those of the dependencies, at most 256, none run). Each is a dependency's workspace root, at the guest place that keeps its layout: the guest sees the project at `/work` and resolves `..` up to `/` and no further, so `../vendor` is `/vendor`. A folder whose place is a system folder (`/etc`, `/usr` and the like), `/work`, `/.poet-sandbox`, a name a grant cannot have, or taken by another folder, is left out and named; a host path with a control character or a quote is left out too (a backslash is written escaped). Written commented out: a folder is packed whole into the guest's world, so the user grants it by removing the `#` |
| `git_remote(folder)`, `remote_of_config(text)`, `GitRemote::parse(url)`, `Transport` | The project's git remote: `origin`, else the first, from `.git/config`, a `.git` file's `gitdir:` or a worktree's `commondir`; any URL form git takes, with its host checked by the core's rule, the HTTPS form of an SSH or `git://` remote, and a port the relay does not carry. A user name or password is never kept, and nothing outside a safe set of characters is |
| `detect(folder)`, `Detected`, `DEFAULT_VERSIONS` | The toolchains a project uses, as `poet-sandbox-packs`'s `needs` reads them from the project's files: the project's exact pin, else the kind's default version; a Rust project also brings the `userland`, whose C compiler it links with |
| `schema()` | The JSON Schema of the file. Its properties are the keys `parse` reads, and it refuses the others; `hosts` and `secrets` are the properties of `poet_proxy_toml::schema()` |

## Tests

`tests/policy.rs` checks what the file means, each refusal, that no secret value is printed, and that the schema describes exactly the keys the parser reads. It checks that the network section is the one `poet_proxy_toml::parse` reads, refused with the same identity, that the secret store is never asked about a secret the section refuses, and that a host name of more than 253 characters is refused by the schema and the parser alike.

`tests/remote_properties.rs` checks, the same way, that random and altered remotes and configurations never panic or end a comment in the policy, and that a remote's user name and password never reach its result or the policy.

`tests/properties.rs` ([ADR p34v](../../docs/adr/sandbox-architecture.md)) checks, with a fixed seed, that the schema accepts exactly the files the product accepts (parse, `Policy::from_file`, then the core's `World::validate`), validated by `jsonschema`, for files whose other rules hold: folders that exist, secrets that have values and are bound to allowed hosts, and guest paths used once. It also checks that the schema's patterns for a guest path and a host name are the core's rules, that random and altered text never makes `parse` panic, and that a valid file means the values it was made from.

---
number: 0067
title: "A workspace's first policy proposes its registry and git hosts, written out but not allowed"
type: piece
status: Approved
date: 2026-12-09
amends: [0019, 0051]
needs: [0008, 0017, 0019, 0048, 0051, 0066]
---
# ADR 0067: A workspace's first policy proposes its registry and git hosts, written out but not allowed

Approved by the owner's standing instruction of 2026-12-09 to approve ampoule's ADRs with the recommended options.

## Context

`ampoule policy init` writes a workspace's first policy with the toolchains its project uses ([ADR 0051](0051-a-workspace-policy-from-the-projects-toolchains.md), [ADR 0052](0052-rust-brings-its-linker.md)). It names no host, so the first `cargo build`, `npm install` or `go build` in the guest is refused by the relay, and the user must find and type the registry's host names, and the git host's, by hand. [ADR 0019](0019-toolchain-packs.md) named a second command for this, `policy suggest`; a second command would be a second way to start a policy.

A host in `hosts` lets the guest's traffic out to it: through a tunnel the relay does not read ([ADR 0008](0008-https-through-the-relay.md)), or inspected when a secret is bound to it ([ADR 0017](0017-https-inspection.md)). A secret's value is in the system's keychain ([ADR 0066](0066-secrets-and-the-receipt-key-in-the-keychain.md)); the guest holds a placeholder, which the relay replaces in an `Authorization` header only.

### The hosts each toolchain fetches from

Checked on 2026-12-09, with the registries' own answers:

| Tool | Hosts | How it was checked |
|---|---|---|
| `rust` | `index.crates.io`, `static.crates.io` | `https://index.crates.io/config.json` gives `"dl": "https://static.crates.io/crates"`; a download from `crates.io/api/v1/…/download` is a `302` to `static.crates.io`, so cargo's default sparse index reaches only these two |
| `node` | `registry.npmjs.org` | a package's `dist.tarball` is on `registry.npmjs.org` itself |
| `go` | `proxy.golang.org`, `sum.golang.org` | a module's `.zip` from the proxy and a `lookup` from the checksum database answer `200`, without a redirect |
| `gcc` | none | it fetches nothing |

### The field

| Who | How a sandbox's network allowlist starts |
|---|---|
| Claude Code's sandbox on the machine | empty; the user adds hosts in its settings, or answers a prompt per host |
| Claude Code on the web | a "Trusted" default of about 200 hosts in many categories, registries of ten languages among them |
| Codex in the cloud | a preset the user picks: none, "Common dependencies" (some 70 to 80 hosts) or all, plus the user's own |
| Deno | `--allow-net`, written by the user, or a prompt per host |
| Dev containers | no network policy |

No product in this list proposes the hosts from the project's own files: an allowlist is either empty or a broad preset, and a preset allows hosts the project never uses. Not verified: the exact lists of the two presets, which their pages were not read for; the counts are from third-party descriptions.

## Decision

- **`policy init` proposes the hosts in the same file,** and no new command: `policy suggest` is dropped. There is one way to start a policy.
- **The registry hosts of each detected toolchain** are those of the table above, kept in one table in `ampoule-policy` beside the detection.
- **The git host is the host of the project's remote,** read from the project's git configuration: the remote `origin`, else the first remote. `.git` may be a folder, or a file naming the folder (`gitdir:`), and a worktree's configuration is in its common folder (`commondir`). The remote's URL may be `https://`, `http://`, `ssh://`, `git://`, or the short SSH form `user@host:path`; a local path or `file://` names no host. `url.<base>.insteadOf`, included files and `pushurl` are not read.
- **An SSH or `git://` remote is proposed in its HTTPS form,** `https://<host>/<path>`, because the relay carries HTTP and HTTPS only. The proposal says so, and names the HTTPS URL to use in the guest. The project's own configuration is never changed.
- **An HTTPS remote on a port other than 443** names no host, and the proposal says why: the relay carries port 443 only ([ADR 0008](0008-https-through-the-relay.md)).
- **A user name or a password in a remote's URL is never copied** into the policy, the proposal, the command's output or an error.
- **A git token is proposed as a placeholder secret,** `GIT_TOKEN`, bound to the git host. Its value is never read or written by `policy init`; the comment names `ampoule secret set GIT_TOKEN`.
- **The proposed hosts and the secret are written commented out.** One line, `# hosts = [...]`, holds every proposed host, with a comment above it naming what showed each one, and the secret is a commented `[[secrets]]` block. The user allows them by removing the `#`: deny by default holds, a policy is proposed from the project and never granted from it, and the receipt names only hosts the user wrote down. The toolchains stay written as ADR 0051 decided: a pack is read-only content from a checked catalog, and lets nothing out.
- **Everything read from the project is checked before it is written,** because the policy is TOML and the project's files are not trusted: a host passes the core's host rule (`Host::new`), the remote's name and the HTTPS URL are written only when every character is in a safe set (letters, digits and `-._~/:%+`), and anything else is left out. A newline or a quote from a project's file can never end a comment in the policy.
- **The proposal is in the library.** `ampoule_policy::propose(folder, catalog, arch)` gives a `Proposal`: the toolchains, the hosts with what showed each, the secret, and the remote. `ampoule_vm::propose_policy` and `init_policy` return it, and the command prints it: each proposed host on standard error, and under `--json` the fields `hosts`, `secrets` and `git_remote` of the `policy_init` output, described by `ampoule schema`.

### Criteria

- A project with `Cargo.toml`, `package.json`, `go.mod` and an SSH remote gets a policy whose single commented `hosts` line, uncommented, allows exactly `index.crates.io`, `static.crates.io`, `registry.npmjs.org`, `proxy.golang.org`, `sum.golang.org` and the remote's host, and parses with its secret block uncommented as well.
- The policy as written allows no host and binds no secret.
- Each URL form above gives its host and HTTPS form; a local path names none; a port other than 443 names none, with its reason.
- Property tests with a fixed seed (as [ADR 0010](0010-property-and-fuzz-tests-of-the-parsers.md)): random text and altered remotes never make the remote parser panic; a host it gives always passes `Host::new`; a user name or password put into a generated URL never appears in its result; a policy written from any generated remote parses, and allows no host.
- A test of the consumer crate reads the proposal's hosts with the libraries alone.

## Consequences

**Positive**
- The first dependency fetch of a Rust, Node or Go project needs one `#` removed, not host names found and typed.
- The list is the project's own: two to five hosts, against presets of tens or hundreds.
- Another product can show its user the same proposal, from the same function.

**Negative**
- The user still edits the file once before a fetch works; the proposal does not save that step, by design.
- A project that uses another registry (a cargo source replacement, a `registry=` in `.npmrc`, `GOPROXY`, a git dependency) gets the default hosts and must add its own.
- A remote rewritten by `insteadOf` gets the host as written in the remote.
- The table of registry hosts is kept by hand; a registry that moves its downloads changes it.

## Alternatives considered

- **Write the proposed hosts allowed.** The first fetch would work with no edit. Rejected: the relay would let traffic out to hosts the user never wrote down, chosen by the project's files, which is the grant-from-the-project that ADR 0051 rejected for runs.
- **A flag on `policy init` that writes them allowed.** Rejected for the same reason, and a second way to write the same file.
- **A separate `policy suggest` command,** as ADR 0019 named it. Rejected: two ways to start a policy.
- **A broad preset of registries,** as Codex and Claude Code on the web offer. Rejected: it allows hosts the project does not use; a user who wants them writes them.
- **Read the hosts from lock files** (`resolved` in `package-lock.json`, `source` in `Cargo.lock`). More exact for an alternative registry, but more parsers of untrusted files; left for when a project needs it (open questions).
- **Run `git remote get-url`.** It would apply `insteadOf`, but it starts a program the machine may not have, for one line of a file.

## Open questions

- **Alternative registries:** reading `.cargo/config.toml`, `.npmrc`, `GOPROXY`, and lock files.
- **How git sends the token so the relay can replace it.** The relay replaces the placeholder as written in an `Authorization` header; git's HTTP authentication sends `Basic` with the user name and token encoded in base64, where the placeholder is not written as such. Whether git's `http.extraHeader` with a `Bearer` placeholder is accepted by the common git hosts is not verified. A `git push` is carried out on the host by the outbox (plan step 26), which needs no token in the guest.
- **Proposing hosts for an existing policy,** which `policy init` refuses to replace.

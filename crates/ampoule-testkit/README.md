# ampoule-testkit

Test support for the sandbox of ampoule: fakes of its ports that fail on demand, and the contract each adapter passes. It depends on `ampoule-sandbox`, `ampoule-secrets` and `ampoule-toolchain`, and on [`sequester`](https://github.com/chrysopoet/sequester)'s core and testkit: the fake program and the `Program` contract are sequester's, and `FakeConfiner` runs sequester's fake program.

## The workspace contract

`workspace_contract::Subject` says how to make a `Cloner` for one adapter, and `workspace_contract!(subject)` writes one test for each case: a copy has the source's files and leaves the source alone; added, changed, deleted, renamed and empty files are found; a change with its modification time put back is found; the changes match a model of generated edits; apply makes the source equal the copy and is refused, writing nothing, when the source changed meanwhile; a deleted or dropped copy is gone; a source that is not a folder is refused; apply writes only the changes it is given; the ignore files are those of the copy as it was made (ADR 0022); directories made, removed and renamed are found and applied, and a directory holding what the copy never saw is not removed (ADR 0045); apply, discard and apply again leave only what was applied, a path written after it was listed is refused with `change_moved`, a user's edit during an apply is never overwritten later, a discard takes the caller's present version and discards what is below a directory, and a file written while it is applied is applied whole or refused (ADR 0046).

`FailingCloner` cannot clone: every call fails with `workspace_clone_failed`.

The egress contract also has a case for `open_port`: bytes written to a link reach a host port and come back ([ADR 0030](../../docs/adr/0030-a-host-port-as-a-grant.md)); and one for `open_socket`: a socket made after the link opened is reached, and none there closes the connection ([ADR 0047](../../docs/adr/0047-a-host-socket-as-a-grant.md)).

## The kept-copy contract

`kept_contract::Subject` gives a cloner that keeps into a store, and the store, and `kept_contract!(subject)` writes one test for each case ([ADR 0046](../../docs/adr/0046-a-kept-copy-applied-and-reverted-many-times.md)): a kept copy outlives its value and is applied later; a second session is refused until the first ends; a copy held by a session is not deleted; a discard is refused while a session holds the copy ([ADR 0055](../../docs/adr/0055-no-sync-and-no-forks.md)); and an unknown id is refused.

## The download contract

`download_contract::Subject` gives a `Download` for one adapter, and `download_contract!(subject)` writes one test for each case: a file arrives byte for byte, a file of twelve megabytes arrives whole, and a missing file is an error. The files are served on the loopback by `download::serve_files`. `FakeDownload` passes it: it serves files from memory, fails on demand (`unreachable`) and counts its fetches.

## The secret store contract

`secret_store_contract::Subject` gives a `SecretStore` for one adapter, and `secret_store_contract!(subject)` writes one test for each case ([ADR 0066](../../docs/adr/0066-secrets-and-the-receipt-key-in-the-keychain.md)); attributes after the subject and a `;`, such as `#[ignore = "..."]`, go on every test: nothing is kept for a new account; any bytes are read back as written; a write replaces and says so; an add never replaces; of two adds at once exactly one wins; a delete removes and says whether there was a value; accounts are apart. Each case uses accounts of its own and removes them. `FakeSecretStore` passes it: in memory, shared by its clones, it refuses every call on demand (`refusing`) with `secret_store_failed`, and lists its `accounts`.

## The machine contract

`machine_contract::Subject` says how to make a `Machine`, a world and each kind of command for one adapter, and `machine_contract!(subject)` writes one test for each case (it takes `#[ignore = "..."]` as a second argument for adapters that need a real machine): a booted guest passes the start checks; exit code and output; a command that does not exist is not started; several commands in one guest; a read-write grant is written on the host, a read-only one cannot be, and a host file is read; output over the limit is cut and says so; a guest that expects another build is refused; a command past its time limit is stopped and says so; an interrupted command is stopped and says so; a command's output sink gets what its outcome holds, and gets it before the command ends; a command stopped at its limit does not go on running in the guest ([ADR 0021](../../docs/adr/0021-the-sandbox-session.md)); a command on a terminal gets its input and its size ([ADR 0029](../../docs/adr/0029-a-terminal-in-the-guest.md)).

## The egress contract

`egress_contract::Subject` says how to make an `Egress` that carries a request for `allowed.test` to something that answers `200`, and one that cannot listen; `egress_contract!(subject)` writes one test for each case ([ADR 0011](../../docs/adr/0011-the-command-sandbox-against-its-criteria.md)): a relay with no requests closes with no decisions; an allowed host is answered and recorded, with its path and no query; a host that is not allowed gets `403` with `egress_denied` and is recorded as denied; the decisions while open are the ones `close` returns; an egress that cannot listen fails with `egress_failed`. The cases that send requests run on Unix.

`FakeEgress` is an `Egress` whose relays listen on a Unix socket and answer each plain HTTP request by the rules (`200` with `fake answer`, or `403` with the core's `egress_denied` body), record the decision and contact no host. It can refuse to listen (`cannot_listen`).

## The native contract

`native::Subject` says how to make a `Confiner` and a request for one adapter, and `native_contract!(subject)` writes one test for each case (an attribute such as `#[ignore = "..."]` as a second argument goes on the cases that start programs): a program runs until it is stopped; programs dropped one after another never run out of places; a request that breaks a rule is refused with `policy_invalid`; a socket's path is given only for a socket; a program's standard error is in the caller's file while it runs; a program serves on its socket, through the path given, until it is stopped, and the path goes with it (`Subject::serving`, `None` for a fake, whose program serves nothing). `sleeping_program(dir)` makes a request whose program is a script that waits, written by `write_executable(path, text)`, which a test uses for any script it runs: a `cp` process writes it, so no test holds it open for writing (a script open in another test's child cannot be run, `ETXTBSY`). `FakeConfiner` checks the request by the core's rules and runs a fake service, with a socket's path under `FAKE_SOCKETS` where nothing listens; it can fail to start (`cannot_start`), and answers `can_withhold_gpu` with `withholds_gpu` and `can_withhold_socket` with `withholds_socket`.

`FakeImages` is an `Images` that answers one digest for every folder (`FakeImages::answering`), or, by default, fails as an unreadable image does (`sandbox_unavailable`).

`FakeMachine` passes it, and fails on demand: a network interface, an extra mount, another build, a machine that cannot boot, a guest lost at its first command. Its guest's `stop` returns the machine's `usage`. Its programs are `exit`, `write`, `cat`, `env` (writes its variables), `flood`, `hang` (runs until its limit or interruption), `speak` (writes `first` to the output sink, then hangs) and `late` (hangs for a time, then writes a file); on a terminal, `terminal-echo` (reads a line, writes it back and the terminal's size).

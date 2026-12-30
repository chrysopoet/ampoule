# Local swarms

Measurements of the goal `local-swarms` ([ADR gbuq](https://github.com/chrysopoet/chrysopoet)): what a fork of an agent's session costs, per layer, and how it grows with 1, 8, 32 and 64 forks. Results are in ledgerbook, in the organisation's workspace; read them with `ledgerbook summary --measurement <name>`.

| Spec | Measurement | What it runs |
|---|---|---|
| [fork-cost-session.toml](fork-cost-session.toml) | `fork-cost-session` | The whole session: ampoule's belljar machine over potion's userland pack keeps `sh` at a git repository, its clones each run `git status` and `ls`, then as many are discarded. A model server (4B or 8B) runs beside it; the sum is held to a RAM ceiling of 12, 8 or 5 GiB |
| [fork-cost-layers.toml](fork-cost-layers.toml) | `fork-cost-layers` | carboy layers over the pack's image: made, written, flushed, dropped |
| [fork-cost-belljar.toml](fork-cost-belljar.toml) | `fork-cost-belljar` | belljar's own clone measurement (`clone swarm`) at the same counts |
| [swarm-on-weak-machine.toml](swarm-on-weak-machine.toml) | `swarm-on-weak-machine` | The goal's gates (gbuq's claims): 1 or 64 clones each making one tool call while the model generates beside them, the 8B model held to 8 GiB and the 4B model to 5 GiB; `tps_slowdown` is the share of the model's speed the clones took |
| [fork-priority.toml](fork-priority.toml) | `fork-priority` | The same session with 1 or 64 clones at each priority (normal, utility, background): what one waiting clone pays in `first_result_ms`, and what the model pays in `tps_slowdown` |

potion's userland has no row of its own: it is the pack image every guest and layer reads in place, so a fork adds none of its disk, and its memory is in the session's figures.

## Running

From the repository's root, on a Mac on Apple silicon:

```sh
measurements/local-swarms/prepare.sh
ledgerbook spec run measurements/local-swarms/fork-cost-session.toml
```

[prepare.sh](prepare.sh) builds the harness ([fork-cost](fork-cost/src/main.rs)) and ampoule's runner, signs the runner, links the pack, the models and `llama-server` into `/tmp/local-swarms-run`, and attaches a 53 GiB sparse disk image (10% of the reference machine's free disk) that the kept state lies on. Its header names the pinned models.

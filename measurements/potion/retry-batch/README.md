# potion install batch (ADR f4mr)

A batch of real installs, to show whether an install ever fails for a transient cause, which is the gate for a retry (potion's plan item `retry-on-transient-cause`). It uses step 4b's one-off install program (`../step-4b/prog`), its install world and its case-sensitive volume.

```sh
ledgerbook spec run measurements/potion/retry-batch/install.toml
```

| Spec | Measurement, groups | Checks |
|---|---|---|
| `install.toml` | `potion-install-batch`, `node`, `python`, `go` | Ten installs of each for aarch64 into an empty store; a failure records its variant (`failure`) and the program's exit code (`exit`) |

Runs tagged `spec-error` failed on the spec, which read `exit` as text while the program printed a number; they say nothing about the installs.

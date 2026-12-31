# poet-sandbox-upper

The form of an overlay's upper folder: the folder a layer workspace's changes are written to, over
the caller's folder. It is overlayfs's form, as a file-sharing server writes it for a guest's kernel.
Every reader and writer of the form uses this crate, so the form is kept in one place.

- **Depends on:** `libc` (extended attributes). It must not depend on any other crate of poet-sandbox.
- **Used by:** `poet-sandbox-clone`, which reads a layer's changes from its upper folder, and
  `poet-sandbox-engine`, whose runner writes a run's changes there and shows the folder over the lower one.

| Item | What it does |
|---|---|
| `classify(path)` | What an entry is (`Upper`: a file, a link, a folder and whether it is opaque, or a whiteout), with its metadata |
| `override_mode`, `guest_permissions`, `host_permissions` | The mode the guest gave an entry, from `OVERRIDE`, else the host's |
| `write_whiteout(path)` | Marks a path deleted: an empty file whose `OVERRIDE` mode is a character device |
| `set_override(path, mode)`, `set_opaque(path)` | Writes the guest's mode, and the opaque mark of a folder made again |

| Mark | Meaning |
|---|---|
| `OVERRIDE` (`user.containers.override_stat`) | `UID:GID:0MODE`, the guest's owner and mode with its type bits |
| `OPAQUE` (`trusted.overlay.opaque`) | `y` on a folder that hides the lower folder at its path |

Decided in ADR [494k](../../docs/adr/belljar-runner-and-packs.md) (the layer's reading) and ADR [nbn5](../../docs/adr/belljar-runner-and-packs.md) (the VM tier's overlay).

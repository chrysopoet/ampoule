---
number: 0049
title: "The native sandbox reads a program's folder and its files in place, not from a copy"
type: piece
status: Proposed
date: 2026-12-06
amends: [0017, 0018]
needs: [0017, 0018, 0021, 0044]
---
# ADR 0049: The native sandbox reads a program's folder and its files in place, not from a copy

## Context

On macOS the native sandbox ([ADR 0017](0017-the-engine-sandbox-on-macos.md)) started a program from copies. Each start emptied the slot's container, cloned the program's folder beside the helper and each file into the container with `cp -c`, and ran the copy. On Linux the program already runs in place and reads its files through links ([ADR 0018](0018-the-engine-sandbox-on-linux.md)), so the two systems differed.

An inference server started this way took about 1 s longer than the same server under the macOS sandbox profile it replaces in another product. Measured with ledgerbook on this Mac (aarch64, macOS 27, M5 Pro), spreads given as min to max.

**Where the time went:** a llama.cpp folder of 42 MB, `llama-server --version`, no model, no GPU, 15 runs each after two warm-ups:

| Cell | Median | Spread |
|---|---|---|
| In place, outside any sandbox | 44 ms | 37 to 44 |
| A fresh clone of the folder, outside any sandbox, then run | 792 ms | 768 to 919 |
| A fresh clone with every file read first | 809 ms | 746 to 2284 |
| A fresh plain copy, then run | 769 ms | 724 to 841 |
| The same program in the native sandbox, from the clone | 884 ms | 756 to 1509 |
| `true` in the native sandbox, a folder of one file | 137 ms | 129 to 244 |
| `true` in the native sandbox, the whole folder beside it | 151 ms | 138 to 256 |
| Cloning the folder alone (`cp -c -R -p`) | 31 ms | 19 to 37 |

- **Running a new file costs about 0.75 s** on this Mac, with or without the sandbox. Warm pages make no difference, and a clone costs as much as a plain copy. The cost is the system's first run of an executable it has not seen, not the sandbox, the copy or the size of the folder. Which part of the system pays it is not identified.
- **A cloned model is read cold.** The page cache is kept per file, so a clone does not share the original's cached pages. Under the macOS sandbox profile, a fresh clone of a 2.5 GB model started the server 218 ms later than the original (625 ms against 407 ms, 10 runs each, spreads apart).

A copy protects the program from a change to its folder or files by another process of the same user, between the start and the program's reads. That is the only security property a copy adds over a read-only grant in place (see Consequences).

## Decision

- **A program's folder and its files are read in place**, on macOS as on Linux. The program is a path inside its folder, run where it is. Each file is a link in the container's `files` folder to the caller's file. Nothing is copied at a start. The VM sandbox is unchanged ([ADR 0044](0044-read-only-grants-as-disks.md)).
- **What is read in place is granted read-only, and no more.** On macOS the helper is signed with a read-only exception for the program's folder, each `read_only` folder and each file. A file is granted as that file alone, and a file that is a folder with what is in it. Each path is granted by its own path and, when it differs, its real path. On Linux, Landlock grants the same as before.
- **The program's folder is checked before the start, on both systems.** A start is refused with `policy_invalid` (`NativeNotPrivate`, carrying the path) unless:
  - the folder and the program are owned by the user running ampoule and not writable by group or others;
  - every folder above the folder, after links are followed, is owned by the user or by root, and is not writable by group or others unless it is sticky, as `/tmp` is.

  Root owns `/` and `/Users`, so the rule allows root, not the user alone. A sticky folder keeps another user from renaming or removing an entry the user made in it. A caller whose folder cannot meet the rule copies it to one that does.
- **Files are not checked for their owner.** A model may sit in a folder another user keeps, such as a shared `/opt/models`. The file is read, never run, and the program cannot write it.
- **The rule is in the core**, as `check_in_place`, and each adapter gives it its user's id. Windows has no native sandbox and refuses a start before the check.

## Consequences

**Positive**
- **The server starts at the speed of the profile it replaces.** The same server, model (Qwen3-4B, Q4_K_M), prompt and machine, 10 runs each after a warm-up, in one sitting for each row:

  | Native sandbox | Its start | The macOS sandbox profile's | Verdict |
  |---|---|---|---|
  | Folder and model copied (before) | 1459 ms (1400 to 1930) | 407 ms (401 to 456) | Slower, spreads apart |
  | Folder in place, model copied | 686 ms (679 to 744) | 463 ms (455 to 523) | Slower, spreads apart |
  | Folder and model in place (this decision) | 462 ms (454 to 470) | 406 ms (396 to 456) | Within the noise |

  Output and prompt speed, and the server's memory, are within the noise in the last row.
- **macOS and Linux run a program the same way**, in place, with the same check: one behaviour on every system.
- **Nothing is written per start**, so the disk writes and their cleanup go.

**Negative: what is weakened**
- **No immutable snapshot.** Between the check and the program's last read, another process of the same user can change the folder or a file. A copy protected against that. Such a process already runs as the user and can read and change the user's files, so only the program loses. The program itself still cannot write its folder or its files (tested on this Mac).
- **The check is at the start only.** A change after the start is not seen.
- **The grants name paths, so the helper's profile does too.** The profile is a hash of the entitlements, so each new set of folder and file paths makes a new profile. Its first start signs a helper, and its containers (at most four) stay in `~/Library/Containers`, as every profile's do. A first start took 1.9 s once, by hand; it is not measured.

**Negative: what is not covered**
- The cost of a new executable is measured on this machine and this macOS only. The first start after a reboot is not measured.

## Alternatives considered

- **Keep the copies.** Keeps the snapshot and costs about 1 s at every start. Rejected: the snapshot protects only against a process that already has the user's access.
- **Keep a copy between starts while the folder is unchanged.** Pays the cost once. Rejected: the kept copy is writable by the program during its run, so the program could change what it runs next time. A read-only kept copy adds machinery for no more protection than in place.
- **A caller's SHA-256 of a file, checked at the start.** Narrows the window for the files a caller pins, never closes it, since a file can change after the check. Rejected because of the cost: a SHA-256 of the 2.5 GB model, read warm, takes 990 ms (987 to 991) with `openssl`, which uses the processor's SHA instructions, and 4.39 s with `shasum` (5 runs each). Checking it at every start would undo this decision.
- **Grant a file's folder, not the file.** Fewer profiles when a caller changes models in one folder. Rejected: it lets the program read every other file in that folder.

## Open questions

- Whether a folder on a network or removable volume should be refused. Not decided; not measured.

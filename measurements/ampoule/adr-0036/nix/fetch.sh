#!/bin/sh
# ADR 0037: what it costs, on a Mac, to fetch a Linux Rust toolchain with Nix: rustc, cargo and gcc for
# aarch64-linux from a pinned nixpkgs, substituted from cache.nixos.org (nothing is built). The store is
# emptied first (`nix store gc`), so each run is cold, the nixpkgs source included. Prints one ledgerbook
# run: the time of the fetch alone, the size of the closure and its number of store paths.
set -eu
export PATH="$PATH:/nix/var/nix/profiles/default/bin"
P=github:NixOS/nixpkgs/0239e8531fa85b5e6c75eb4bac462c20a9aae230
NIX="nix --extra-experimental-features nix-command --extra-experimental-features flakes"
$NIX store gc >/dev/null 2>&1
t0=$(python3 -I -c 'import time; print(time.time())')
out=$($NIX build "$P#legacyPackages.aarch64-linux.rustc" "$P#legacyPackages.aarch64-linux.cargo" "$P#legacyPackages.aarch64-linux.gcc" --no-link --print-out-paths 2>/dev/null)
t1=$(python3 -I -c 'import time; print(time.time())')
# shellcheck disable=SC2086
python3 -I -c '
import json, subprocess, sys
paths = sys.argv[3:]
info = json.loads(subprocess.run(["nix", "--extra-experimental-features", "nix-command", "path-info", "--recursive", "--json"] + paths, capture_output=True, text=True, check=True).stdout)
entries = info.values() if isinstance(info, dict) else info
sizes = [e["narSize"] for e in entries]
ms = round((float(sys.argv[2]) - float(sys.argv[1])) * 1000, 1)
print(json.dumps({"measurement": "toolchain-fetch-nix", "observations": [
    {"name": "fetch_ms", "kind": "number", "value": ms, "unit": "ms", "better": "lower"},
    {"name": "closure_bytes", "kind": "number", "value": sum(sizes), "unit": "bytes", "better": "lower"},
    {"name": "store_paths", "kind": "number", "value": len(sizes), "unit": "paths", "better": "lower"}]}))' "$t0" "$t1" $out

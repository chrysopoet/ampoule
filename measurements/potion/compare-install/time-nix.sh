#!/bin/sh
# One run of `nix build nixpkgs#ATTR` for the comparison (potion ADR p2vx, plan item
# comparison-with-alternatives), printed as one JSON run for ledgerbook. Usage:
#   time-nix.sh ATTR first|kept
# The Nix store is the machine's own and cannot be relocated (a store at another path cannot take the
# binary cache's paths), so `first` removes only the toolchain's own output path, which nothing else
# refers to; its dependencies (such as the C library) stay, and the run is a lower bound for a
# machine that has never run Nix. `kept` builds with that path in place. `store_bytes` is the
# closure of the toolchain, and `own_bytes` its own path.
set -e
attr="$1"
mode="$2"
export NIX_CONFIG="experimental-features = nix-command flakes"
out=$(nix eval --raw "nixpkgs#$attr.outPath")
if [ "$mode" = first ] && [ -e "$out" ]; then
	nix store delete "$out" >/dev/null 2>&1
fi
start=$(python3 -c 'import time; print(time.time_ns())')
if nix build --no-link "nixpkgs#$attr" >/dev/null 2>&1; then
	passed=true
else
	passed=false
fi
end=$(python3 -c 'import time; print(time.time_ns())')
closure=0
own=0
if [ "$passed" = true ]; then
	closure=$(nix path-info -S "$out" | awk '{ print $2 }')
	own=$(nix path-info "$out" --json --json-format 1 2>/dev/null | python3 -I -c 'import json,sys; print(list(json.load(sys.stdin).values())[0]["narSize"])' || echo 0)
fi
printf '{"install_ms": %s, "passed": %s, "store_bytes": %s, "own_bytes": %s}\n' "$(( (end - start) / 1000000 ))" "$passed" "$closure" "$own"

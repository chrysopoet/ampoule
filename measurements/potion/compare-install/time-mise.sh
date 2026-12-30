#!/bin/sh
# One run of `mise install KIND@VERSION` for the comparison (potion ADR p2vx, plan item
# comparison-with-alternatives), printed as one JSON run for ledgerbook. Usage:
#   time-mise.sh KIND VERSION first|kept
# `first` empties mise's data and download cache for the kind before the run, so nothing is kept.
# `kept` leaves them as the cell's `first` run left them, so the install is served from the cache.
# Its own state is per kind, under /tmp/potion-compare-mise/KIND, and is removed by `first`.
set -e
kind="$1"
version="$2"
mode="$3"
root="/tmp/potion-compare-mise/$kind"
if [ "$mode" = first ]; then
	rm -rf "$root"
fi
mkdir -p "$root/data" "$root/cache"
export MISE_DATA_DIR="$root/data" MISE_CACHE_DIR="$root/cache" MISE_YES=1
start=$(python3 -c 'import time; print(time.time_ns())')
if mise install "$kind@$version" >/dev/null 2>"$root/stderr.log"; then
	passed=true
else
	passed=false
fi
end=$(python3 -c 'import time; print(time.time_ns())')
bytes=$(( $(du -sk "$root/data" | cut -f1) * 1024 ))
printf '{"install_ms": %s, "passed": %s, "store_bytes": %s}\n' "$(( (end - start) / 1000000 ))" "$passed" "$bytes"

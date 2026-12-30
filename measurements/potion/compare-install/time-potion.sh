#!/bin/sh
# One run of potion's pack for KIND, through ampoule's `packs` measurement program (built with
# `cargo build --release -p ampoule-install --example packs` and `-p ampoule-belljar --bin
# ampoule-belljar-runner`, the runner signed with its entitlements, and both in target/release/examples),
# for the comparison (potion ADR p2vx, plan item comparison-with-alternatives). Usage:
#   time-potion.sh KIND VERSION first|cached
# `first` uses an empty store. `cached` uses the kind's store, which the first cached run fills.
# The pinned warm path verifies the kept image directly and builds its sidecar.
set -e
kind="$1"
version="$2"
mode="$3"
bin=target/release/examples/packs
root=/tmp/potion-compare-potion/$kind
vol=/tmp/potion-cs-mnt/compare-$kind
if [ "$mode" = cached ]; then
	if [ -n "${WARM_VOLUME:-}" ]; then
		root=$WARM_VOLUME/$kind
		vol=$WARM_VOLUME
	fi
	case "$kind:$version" in
		node:26.14.0) pin=f3d603ed8cb06d46b66352b3a12ac4f76dcf4be59c11b96bb06e50223281df79 ;;
		python:3.13.18) pin=9cfb37c84395c922c60c5125baa353a0f8d53ba6c63315bc1a81e165e399bc03 ;;
		go:1.27.4) pin=8175eb7c755743b8e3b4981432e93a80021e5c0dd23dfe8582db38d6e3007008 ;;
		*) echo "no benchmark pin for $kind $version" >&2; exit 2 ;;
	esac
fi
mkdir -p "$vol"
if [ "$mode" = first ]; then
	rm -rf "$root"
fi
mkdir -p "$root"
if [ "$mode" = cached ] && [ -z "$(ls -A "$root")" ]; then
	"$bin" potion --kind "$kind" --version "$version" --mode cached --store "$root" --volume "$vol" >/dev/null
fi
if [ "$mode" = cached ]; then
	exec "$(dirname "$0")/vmprof/target/release/warm" direct "$root" "$pin" "$vol"
fi
"$bin" potion --kind "$kind" --version "$version" --mode "$mode" --store "$root" --volume "$vol" |
	python3 -I -c 'import json,sys; o=json.load(sys.stdin); o["install_ms"]=o.get("fetch_ms"); print(json.dumps(o))'

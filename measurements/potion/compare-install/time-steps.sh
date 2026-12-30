#!/bin/sh
# The steps of a first install on the host, with no VM, for the same archive potion's script
# fetches (potion ADR p2vx, the comparison): `discover_ms` (Python only: the release tags and their
# SHA256SUMS files the script reads to find the build), `download_ms`, `sha_ms`, `untar_ms`, and
# `total_ms`. One JSON run on stdout. Usage: time-steps.sh node|python|go VERSION
set -e
kind="$1"
v="$2"
d=$(mktemp -d /tmp/potion-steps.XXXXXX)
trap 'rm -rf "$d"' EXIT
now() { python3 -I -c 'import time; print(time.time_ns() // 1000000)'; }
t0=$(now)
discover=0
case "$kind" in
node)
	name="node-v$v-darwin-arm64.tar.gz"
	url="https://nodejs.org/dist/v$v/$name"
	;;
go)
	name="go$v.darwin-arm64.tar.gz"
	url="https://dl.google.com/go/$name"
	;;
python)
	repo="https://github.com/astral-sh/python-build-standalone"
	t="aarch64-apple-darwin"
	s=$(now)
	curl -fsSL "$repo.git/info/refs?service=git-upload-pack" | tr '\000' '\n' |
		sed -n 's|^[0-9a-f]* refs/tags/\([0-9]\{8\}\)$|\1|p' | sort -r >"$d/tags"
	tag=""
	while read -r r; do
		curl -fsSL "$repo/releases/download/$r/SHA256SUMS" >"$d/sums"
		if grep -q "cpython-$v+$r-$t-install_only.tar.gz" "$d/sums"; then
			tag="$r"
			break
		fi
	done <"$d/tags"
	[ -n "$tag" ] || exit 1
	discover=$(($(now) - s))
	name="cpython-$v+$tag-$t-install_only.tar.gz"
	url="$repo/releases/download/$tag/$name"
	;;
esac
s=$(now)
curl -fsSL -o "$d/$name" "$url"
download=$(($(now) - s))
s=$(now)
shasum -a 256 "$d/$name" >/dev/null
sha=$(($(now) - s))
mkdir "$d/unpack"
s=$(now)
tar -xzf "$d/$name" -C "$d/unpack"
untar=$(($(now) - s))
total=$(($(now) - t0))
printf '{"discover_ms": %s, "download_ms": %s, "sha_ms": %s, "untar_ms": %s, "total_ms": %s, "archive_bytes": %s, "passed": true}\n' \
	"$discover" "$download" "$sha" "$untar" "$total" "$(wc -c <"$d/$name" | tr -d ' ')"

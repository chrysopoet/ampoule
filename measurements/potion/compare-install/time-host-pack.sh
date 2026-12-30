#!/bin/sh
# A pack made on the host with no VM, from the Linux archive potion's script fetches (potion ADR
# p2vx, plan item install-without-vm): download, checksum, untar into the pack's folder on the
# case-sensitive volume, and the digest of that folder. `match` is true when the digest is the one
# of the pack the VM install keeps. One JSON run on stdout.
# Usage: time-host-pack.sh node|python|go VERSION EXPECTED_DIGEST
set -e
kind="$1"
v="$2"
want_digest="$3"
vol=/tmp/potion-cs-mnt
tool=/tmp/hostdigest/target/release/hostdigest
d=$(mktemp -d "$vol/hostpack.XXXXXX")
trap 'rm -rf "$d"' EXIT
now() { python3 -I -c 'import time; print(time.time_ns() // 1000000)'; }
t0=$(now)
discover=0
want_sha=""
case "$kind" in
node)
	name="node-v$v-linux-arm64.tar.gz"
	base="https://nodejs.org/dist/v$v"
	url="$base/$name"
	curl -fsSL "$base/SHASUMS256.txt" >"$d/sums"
	want_sha=$(awk -v f="$name" '$2 == f { print $1 }' "$d/sums")
	;;
go)
	name="go$v.linux-arm64.tar.gz"
	url="https://dl.google.com/go/$name"
	want_sha=$(curl -fsSL "$url.sha256" | tr -d ' \n')
	;;
python)
	repo="https://github.com/astral-sh/python-build-standalone"
	t="aarch64-unknown-linux-gnu"
	s=$(now)
	curl -fsSL "$repo.git/info/refs?service=git-upload-pack" | tr '\000' '\n' |
		sed -n 's|^[0-9a-f]* refs/tags/\([0-9]\{8\}\)$|\1|p' | sort -r >"$d/tags"
	tag=""
	while read -r r; do
		curl -fsSL "$repo/releases/download/$r/SHA256SUMS" >"$d/sums"
		line=$(grep "cpython-$v+$r-$t-install_only_stripped.tar.gz" "$d/sums" || true)
		# As potion's script: the first build of the version, the oldest release that has it.
		if [ -n "$line" ]; then
			tag="$r"
			want_sha=$(echo "$line" | cut -d' ' -f1)
			continue
		fi
		[ -z "$tag" ] || break
	done <"$d/tags"
	[ -n "$tag" ] || exit 1
	discover=$(($(now) - s))
	name="cpython-$v+$tag-$t-install_only_stripped.tar.gz"
	url="$repo/releases/download/$tag/$name"
	;;
esac
s=$(now)
curl -fsSL -o "$d/$name" "$url"
download=$(($(now) - s))
s=$(now)
got=$(shasum -a 256 "$d/$name" | cut -d' ' -f1)
sha=$(($(now) - s))
[ -n "$want_sha" ] && [ "$want_sha" = "$got" ]
mkdir "$d/unpack" "$d/pack"
s=$(now)
tar -p --no-same-owner -xzf "$d/$name" -C "$d/unpack"
case "$kind" in
node) mv "$d/unpack/node-v$v-linux-arm64"/* "$d/pack/" ;;
go) mv "$d/unpack/go" "$d/pack/go" ;;
python) mv "$d/unpack/python" "$d/pack/python" ;;
esac
untar=$(($(now) - s))
s=$(now)
got_digest=$("$tool" "$d/pack")
digest=$(($(now) - s))
total=$(($(now) - t0))
match=false
[ "$got_digest" = "$want_digest" ] && match=true
printf '{"discover_ms": %s, "download_ms": %s, "sha_ms": %s, "untar_ms": %s, "digest_ms": %s, "total_ms": %s, "match": %s, "digest": "%s"}\n' \
	"$discover" "$download" "$sha" "$untar" "$digest" "$total" "$match" "$got_digest"

#!/bin/sh
# potion ADR 7f78, the Go criterion: a root made of potion's packs alone, with no guest image, on
# the case-sensitive volume of step 4b (/tmp/potion-cs-mnt, its setup.sh mounts it), because the
# userland holds names that differ only in case:
#   /              the userland pack, potion-apk 2026.12.14, digest 65f44f31...6967 (step 4b's install)
#   /usr/local/go  the Go pack, potion-go 1.27.4, digest 8175eb7c...7008 (install.toml's)
#   /work          hello.go
# Each pack must be in its folder and have its pinned digest. Packed by carboy.
#   sh make-root.sh   -> /tmp/potion-cs-mnt/root-7/ and /tmp/potion-step-7/root.img
set -eu
C=.
P=/tmp/potion-step-4b/prog-target/release/userland-docker
V=/tmp/potion-cs-mnt
for pack in "$V/userland /tmp/potion-step-4b/store 65f44f315a3867509cb3dd01115a1b5ec6f2e1e51f87e988c0f9c16676b16967" \
            "/tmp/potion-step-7/go /tmp/potion-step-7/store 8175eb7c755743b8e3b4981432e93a80021e5c0dd23dfe8582db38d6e3007008"; do
  set -- $pack
  got=$("$P" keep --store "$2" --folder "$1")
  case $got in *"\"digest\":\"$3\""*) ;; *) echo "make-root: $1 is not $3: $got" >&2; exit 1 ;; esac
done
R=$V/root-7
rm -rf "$R" && mkdir -p /tmp/potion-step-7
cp -cR "$V/userland" "$R"
mkdir -p "$R/tmp" "$R/root" "$R/work" "$R/usr/local"
cp -cR /tmp/potion-step-7/go/. "$R/usr/local/"
cat > "$R/work/hello.go" <<'GO'
package main

import (
	"crypto/sha256"
	"fmt"
	"runtime"
	"sync"
)

func main() {
	var wg sync.WaitGroup
	sums := make([]int, 8)
	for i := range sums {
		wg.Add(1)
		go func() { defer wg.Done(); sums[i] = i * i }()
	}
	wg.Wait()
	total := 0
	for _, s := range sums {
		total += s
	}
	sum := sha256.Sum256([]byte("potion"))
	fmt.Printf("%s %d %x\n", runtime.Version(), total, sum[:4])
}
GO
cd "$C/${BELLJAR_ROOT:-../belljar}"
cargo build --release --quiet --example measure
target/release/examples/measure pack "$R" /tmp/potion-step-7/root.img

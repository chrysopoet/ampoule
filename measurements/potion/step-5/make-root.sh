#!/bin/sh
# potion ADR c3wr, the Node criterion: a root made of potion's packs alone, with no guest image, on
# the case-sensitive volume of step 4b (/tmp/potion-cs-mnt, its setup.sh mounts it), because the
# userland holds names that differ only in case:
#   /           the userland pack, potion-apk 2026.12.14, digest 65f44f31...6967 (step 4b's install)
#   /usr/local  the Node pack, potion-node 26.14.0, digest f3d603ed...df79 (install.toml's)
#   /work       hello.js
# Each pack must be in its folder and have its pinned digest. Packed by carboy.
#   sh make-root.sh   -> /tmp/potion-cs-mnt/root-5/ and /tmp/potion-step-5/root.img
set -eu
C=.
P=/tmp/potion-step-4b/prog-target/release/userland-docker
V=/tmp/potion-cs-mnt
for pack in "$V/userland /tmp/potion-step-4b/store 65f44f315a3867509cb3dd01115a1b5ec6f2e1e51f87e988c0f9c16676b16967" \
            "/tmp/potion-step-5/node /tmp/potion-step-5/store f3d603ed8cb06d46b66352b3a12ac4f76dcf4be59c11b96bb06e50223281df79"; do
  set -- $pack
  got=$("$P" keep --store "$2" --folder "$1")
  case $got in *"\"digest\":\"$3\""*) ;; *) echo "make-root: $1 is not $3: $got" >&2; exit 1 ;; esac
done
R=$V/root-5
rm -rf "$R" && mkdir -p /tmp/potion-step-5
cp -cR "$V/userland" "$R"
mkdir -p "$R/tmp" "$R/root" "$R/work"
cp -cR /tmp/potion-step-5/node/. "$R/usr/local/"
printf 'console.log(`node ${process.version} ${6 * 7}`);\n' > "$R/work/hello.js"
cd "$C/${BELLJAR_ROOT:-../belljar}"
cargo build --release --quiet --example measure
target/release/examples/measure pack "$R" /tmp/potion-step-5/root.img

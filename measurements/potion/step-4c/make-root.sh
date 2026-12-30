#!/bin/sh
# potion ADR n5rb, the userland's criterion: a root made of potion's packs alone, with no guest
# image, on the case-sensitive volume of step 4b (/tmp/potion-cs-mnt, its setup.sh mounts it):
#   /           the userland pack, potion-apk 2026.12.15 (gcc among it), digest b5c1afc2...d6fb
#   /usr/local  the Rust pack, potion-rust 1.100.1 (cargo/ and rustup/), digest b1bc621b...27d7
#   /work       repo/, a git repository of one commit; hello.c; hello.rs
# Each pack is installed by potion's install_pack in step 4b's one-off Docker install world when
# its folder is missing, and kept in potion's store under its digest, which must be the pinned one.
# Packed by carboy.   sh make-root.sh   -> /tmp/potion-cs-mnt/root-4c/ and /tmp/potion-step-4c/root.img
set -eu
C=.
P=/tmp/potion-step-4b/prog-target/release/userland-docker
V=/tmp/potion-cs-mnt
S=/tmp/potion-step-4b/store
cargo build --release --quiet --manifest-path "$C/measurements/potion/step-4b/prog/Cargo.toml" --target-dir /tmp/potion-step-4b/prog-target
test -d "$V/userland" || "$P" first --store "$S" --scratch "$V/tmp" --keep-folder "$V/userland" >/dev/null
test -d "$V/rust" || "$P" first --kind rust --version 1.100.1 --store "$S" --scratch "$V/tmp" --keep-folder "$V/rust" >/dev/null
for pack in "userland b5c1afc2273f734a1e0b0d67114d502242608203ff561dd6fcc0772f1e10d6fb" \
            "rust b1bc621bec9bfb86becde15dfa89cfff400c33f6cca7e552c7f3fe84c1bf27d7"; do
  set -- $pack
  got=$("$P" keep --store "$S" --folder "$V/$1")
  case $got in *"\"digest\":\"$2\""*) ;; *) echo "make-root: the $1 pack is not $2: $got" >&2; exit 1 ;; esac
done
R=$V/root-4c
rm -rf "$R" && mkdir -p /tmp/potion-step-4c
cp -cR "$V/userland" "$R"
mkdir -p "$R/usr/local" "$R/tmp" "$R/root" "$R/work/repo"
cp -cR "$V/rust/cargo" "$V/rust/rustup" "$R/usr/local/"
printf 'one file\n' > "$R/work/repo/README"
(cd "$R/work/repo" && git init -q -b main && git add README \
  && GIT_AUTHOR_DATE=2026-12-14T00:00:00Z GIT_COMMITTER_DATE=2026-12-14T00:00:00Z \
     git -c user.name=criterion -c user.email=criterion@example.invalid commit -q -m one)
printf '#include <stdio.h>\nint main(void) { puts("c ok"); return 0; }\n' > "$R/work/hello.c"
printf 'fn main() { println!("rust ok"); }\n' > "$R/work/hello.rs"
cd "$C/${BELLJAR_ROOT:-../belljar}"
cargo build --release --quiet --example measure
target/release/examples/measure pack "$R" /tmp/potion-step-4c/root.img

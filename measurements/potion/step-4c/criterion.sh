#!/bin/sh
# potion ADR n5rb, the userland's criterion, in a belljar world whose root is make-root.sh's image
# of potion's packs, with no guest image: `sh -c`, `ls` and `git status` from the userland pack; a
# C program compiled and linked by its gcc; a Rust program compiled by the Rust pack and linked
# through that gcc. Each program built is run. Exits 0 only when every answer is the expected one.
set -eu
B=${BELLJAR_BIN:-belljar}
rm -f /tmp/potion-step-4c/world.layer
out=$("$B" run --image /tmp/potion-step-4c/root.img --layer /tmp/potion-step-4c/world.layer -- \
  /tmp/potion-cs-mnt/root-4c/usr/bin/dash -c '
export HOME=/root PATH=/usr/local/rustup/toolchains/1.100.1-aarch64-unknown-linux-gnu/bin:/usr/bin:/bin
sh -c "echo sh ok"
ls /work
cd /work/repo && git status --porcelain=v1 --branch && git log --oneline
cd /tmp
gcc -O1 -o hello-c /work/hello.c && ./hello-c
rustc -o hello-rs /work/hello.rs && ./hello-rs' 2>/dev/null)
want='sh ok
hello.c
hello.rs
repo
## main
'"$(git -C /tmp/potion-cs-mnt/root-4c/work/repo log --oneline)"'
c ok
rust ok'
[ "$out" = "$want" ] || { printf 'got:\n%s\nwant:\n%s\n' "$out" "$want" >&2; exit 1; }

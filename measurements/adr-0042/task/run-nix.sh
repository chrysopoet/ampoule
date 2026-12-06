#!/bin/sh
# ADR 0043: the task of ADR 0014's spike 1 with a toolchain from Nix (nixpkgs pinned: rustc and cargo 1.99.1, gcc 16.2.0).
# Modes: nix-docker (in a Linux container of the nixos/nix image, the Nix store on a Docker volume that
# earlier runs filled, so the toolchain is not fetched in the run; the target in a tmpfs), nix-docker-start
# (the same container running `true` in the Nix shell, which is the cost of the container and of Nix's
# evaluation), nix-host (on the Mac, with the nixpkgs rustc and cargo for aarch64-darwin, and the
# system's C compiler). Prints one ledgerbook run; exits non-zero when the tests fail.
set -eu
how=$1
T=/tmp/ampoule-bench/task
P=github:NixOS/nixpkgs/0239e8531fa85b5e6c75eb4bac462c20a9aae230
NIX="nix --extra-experimental-features nix-command --extra-experimental-features flakes"
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
work=$(mktemp -d /tmp/ampoule-bench/task-nix.XXXXXX)
trap 'rm -rf "$work"' EXIT
cp -c -R -p "$T/host-project" "$work/p"
case $how in
nix-docker | nix-docker-start)
    if [ "$how" = nix-docker ]; then cmd="$edit && cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=\$?; tail -20 /tmp/log >&2; exit \$s"; else cmd=true; fi
    docker run --rm --tmpfs /tmp:exec,size=7g -v nixstore:/nix -v "$work/p:/work" -v "$T/vendor:$T/vendor:ro" -w /work \
        -e CARGO_TARGET_DIR=/tmp/target -e CARGO_HOME=/tmp/cargo nixos/nix:latest \
        sh -c "$NIX shell $P#legacyPackages.aarch64-linux.rustc $P#legacyPackages.aarch64-linux.cargo $P#legacyPackages.aarch64-linux.gcc -c sh -c '$cmd'"
    ;;
nix-host)
    export PATH="$PATH:/nix/var/nix/profiles/default/bin"
    (cd "$work/p" && $NIX shell "$P#rustc" "$P#cargo" -c sh -c "$edit && CARGO_TARGET_DIR=$work/target cargo test --workspace --offline --locked -q >$work/log 2>&1") || { tail -20 "$work/log" >&2; exit 1; }
    ;;
*) echo "usage: run-nix.sh nix-docker|nix-docker-start|nix-host" >&2; exit 2 ;;
esac
printf '{"measurement":"sandbox-task-compare","observations":[{"name":"tests_passed","kind":"flag","value":true}]}\n'

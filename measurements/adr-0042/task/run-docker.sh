#!/bin/sh
# ADR 0043: the task of ADR 0014's spike 1 in Docker Desktop, for comparison with the sandbox. A fresh
# clone of the project (as the host mode makes), the vendored crates read-only, the line appended and
# spike.rs added, `cargo test --workspace --offline --locked` with a cold target in the `rust:1.100.1`
# image. Modes: docker-zig (the sandbox's C compiler), docker-tmpfs (the target in a tmpfs, as the sandbox's guest has it) and docker-disk (the
# target in the container's own file system). Prints one ledgerbook run; exits non-zero when the tests fail.
set -eu
how=$1
T=/tmp/ampoule-bench/task
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
case $how in
docker-tmpfs) opts="--tmpfs /tmp:exec,size=7g"; env="CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo" ;;
docker-disk) opts=""; env="CARGO_TARGET_DIR=/target" ;;
docker-zig)
    # As docker-tmpfs, with the C compiler of the sandbox's packs (Zig 0.17.1, as cc, c++ and ar) in place of gcc.
    zig=$(echo /tmp/ampoule-bench/home/.chrysopoet/ampoule/toolchains/9108eda5*/pack)
    opts="--tmpfs /tmp:exec,size=7g -v $zig:/toolchains/zig:ro"; env="CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo"; pre='export PATH=/toolchains/zig/bin:$PATH && ' ;;
*) echo "usage: run-docker.sh docker-tmpfs|docker-disk|docker-zig" >&2; exit 2 ;;
esac
work=$(mktemp -d /tmp/ampoule-bench/task-docker.XXXXXX)
trap 'rm -rf "$work"' EXIT
cp -c -R -p "$T/host-project" "$work/p"
# shellcheck disable=SC2086
docker run --rm $opts -v "$work/p:/work" -v "$T/vendor:$T/vendor:ro" -w /work -e "${env% *}" -e "${env#* }" rust:1.100.1 \
    sh -c "${pre:-}$edit && cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=\$?; tail -20 /tmp/log >&2; exit \$s"
printf '{"measurement":"sandbox-task-compare","observations":[{"name":"tests_passed","kind":"flag","value":true}]}\n'

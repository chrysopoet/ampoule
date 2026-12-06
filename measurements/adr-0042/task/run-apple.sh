#!/bin/sh
# ADR 0043: the task of ADR 0014's spike 1 in Apple's `container`, for comparison with the sandbox. As
# run-docker.sh docker-tmpfs: a fresh clone of the project, the vendored crates read-only, the target in
# a tmpfs, the `rust:1.100.1` image, 14 CPUs and 8 GiB as the sandbox's guest has. Prints one ledgerbook
# run; exits non-zero when the tests fail.
set -eu
T=/tmp/ampoule-bench/task
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
work=$(mktemp -d /tmp/ampoule-bench/task-apple.XXXXXX)
trap 'rm -rf "$work"' EXIT
cp -c -R -p "$T/host-project" "$work/p"
container run --rm -c 14 -m 8g --tmpfs /tmp -v "$work/p:/work" -v "$T/vendor:$T/vendor:ro" -w /work \
    -e CARGO_TARGET_DIR=/tmp/target -e CARGO_HOME=/tmp/cargo docker.io/library/rust:1.100.1 \
    sh -c "$edit && cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=\$?; tail -20 /tmp/log >&2; exit \$s"
printf '{"measurement":"sandbox-task-compare","observations":[{"name":"tests_passed","kind":"flag","value":true}]}\n'

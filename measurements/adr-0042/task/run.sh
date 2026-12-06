#!/bin/sh
# ADR 0042: the task of ADR 0014's spike 1, with the packs mounted (virtio-fs) or copied into the
# guest's memory first. Modes: host and sandbox (the 4 GiB run of /tmp/ampoule-bench/task/run-packs.sh),
# mount-8g, ram-8g (the packs copied to /tmp/tc, the Zig scripts pointed at the copy), copy-8g (only the
# copy). Prints one ledgerbook run; exits non-zero when the guest fails.
set -eu
how=$1
T=/tmp/ampoule-bench/task; H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
P=/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/measurements/adr-0042/task/policy-8g.toml
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
copy='mkdir -p /tmp/tc && cp -a /toolchains/rust /tmp/tc/rust && cp -a /toolchains/zig /tmp/tc/zig && sed -i "s#/toolchains/zig#/tmp/tc/zig#g" /tmp/tc/zig/bin/*'
test_='CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=$?; tail -20 /tmp/log >&2; exit $s'
case $how in
host|sandbox) exec "$T/run-packs.sh" "$how" ;;
mount-8g) script="$edit && $test_" ;;
ram-8g) script="$copy && export PATH=/tmp/tc/rust/bin:/tmp/tc/zig/bin:\$PATH && $edit && $test_" ;;
copy-8g) script="$copy" ;;
*) echo "usage: run.sh host|sandbox|mount-8g|ram-8g|copy-8g" >&2; exit 2 ;;
esac
out=$(mktemp)
(cd "$H/task" && DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$P" --timeout 10m -- sh -c "$script") > "$out"
exact=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)
c = d["changeset"]
print("true" if c == {"added": ["crates/ampoule/src/spike.rs"], "changed": ["crates/ampoule/src/lib.rs"], "deleted": []} or sys.argv[2] == "copy-8g" else "false")' "$out" "$how") || { rm -f "$out"; exit 1; }
rm -f "$out"
printf '{"measurement":"sandbox-task-ram","observations":[{"name":"changeset_exact","kind":"flag","value":%s}]}\n' "$exact"

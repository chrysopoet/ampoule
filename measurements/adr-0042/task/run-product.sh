#!/bin/sh
# ADR 0042 to 0045 together: the task of ADR 0014's spike 1 through the product, as a user runs it:
# `ampoule vm run` with the Rust and gcc packs (disks, from the store, fetched the first time) and the
# vendored crates as a read-only grant (a disk, by the rule of ADR 0044). `host` runs the task on the
# host as run-packs.sh does. Prints one ledgerbook run; exits non-zero when the guest fails or its
# changeset is not exactly the two changes.
set -eu
how=$1
T=/tmp/ampoule-bench/task; H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
case $how in
host) exec "$T/run-packs.sh" host ;;
product) ;;
*) echo "usage: run-product.sh host|product" >&2; exit 2 ;;
esac
work=$(mktemp -d /tmp/ampoule-bench/product.XXXXXX)
trap 'rm -rf "$work"' EXIT
cat > "$work/policy.toml" <<POLICY
toolchains = ["rust@1.100.1", "gcc@16.2.0"]
image_digest = "d74179314fc4fc7e8469c96c7786913914b9ac0d569d0a9a69b0c7e4469cbd4a"
memory_mib = 8192
cpus = 14

[[grants]]
host = "$T/vendor"
guest = "/vendor"
access = "ro"
POLICY
chmod 600 "$work/policy.toml"
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
(cd "$H/task" && DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$work/policy.toml" --timeout 10m -- \
    sh -c "$edit && CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=\$?; tail -20 /tmp/log >&2; exit \$s") > "$work/out.json"
exact=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)
c = d["changeset"]
print("true" if c == {"added": ["crates/ampoule/src/spike.rs"], "changed": ["crates/ampoule/src/lib.rs"], "deleted": []} else "false")
vendor = [g for g in d["receipt"]["grants"] if g["guest"] == "/vendor"][0]
sys.stderr.write("vendor transport: %s\n" % vendor["transport"])' "$work/out.json")
printf '{"measurement":"sandbox-task-product","observations":[{"name":"changeset_exact","kind":"flag","value":%s}]}\n' "$exact"

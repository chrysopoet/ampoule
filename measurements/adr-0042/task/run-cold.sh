#!/bin/sh
# ADR 0043: the task of ADR 0014's spike 1 with the packs as read-only disks, read from the host's disk
# (cold) or from its page cache (warm). Modes: cold-ext4, warm-ext4, cold-erofs, warm-erofs.
# Each run copies the two images with F_NOCACHE, so their pages are not in the host's cache; a warm run
# then reads them once. The guest's part is timed on its own, as `guest_ms`, because the copy is part
# of the command and not of the measurement. Prints one ledgerbook run; exits non-zero when the guest fails.
set -eu
temp=${1%%-*}; fmt=${1#*-}
case $fmt in ext4) ext=img ;; erofs) ext=erofs ;; *) echo "usage: run-cold.sh cold|warm-ext4|erofs" >&2; exit 2 ;; esac
case $temp in cold|warm) ;; *) echo "usage: run-cold.sh cold|warm-ext4|erofs" >&2; exit 2 ;; esac
H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
D=$(cd "$(dirname "$0")" && pwd)
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
test_='CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=$?; tail -20 /tmp/log >&2; exit $s'
work=$(mktemp -d /tmp/spike-cold.XXXXXX)
out=$work/out.json
trap 'rm -rf "$work"' EXIT
python3 -I -c '
import fcntl, os, sys
for name in ("rust", "zig"):
    src, dst = "/tmp/spike-disks/%s.%s" % (name, sys.argv[1]), os.path.join(sys.argv[2], name)
    with open(src, "rb") as s, open(dst, "wb") as d:
        fcntl.fcntl(d.fileno(), fcntl.F_NOCACHE, 1)
        while True:
            chunk = s.read(1 << 22)
            if not chunk:
                break
            d.write(chunk)
        d.flush(); os.fsync(d.fileno())
' "$ext" "$work"
[ "$temp" = warm ] && cat "$work/rust" "$work/zig" > /dev/null
script="mkdir -p /toolchains/rust /toolchains/zig && mount -t $fmt -o ro /dev/vda /toolchains/rust && mount -t $fmt -o ro /dev/vdb /toolchains/zig && export PATH=/toolchains/rust/bin:/toolchains/zig/bin:\$PATH && $edit && $test_"
t0=$(python3 -I -c 'import time; print(time.time())')
(cd "$H/task" && AMPOULE_SPIKE_DISKS=$work/rust:$work/zig DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$D/policy-disk.toml" --timeout 10m -- sh -c "$script") > "$out"
t1=$(python3 -I -c 'import time; print(time.time())')
exact=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)
c = d["changeset"]
print("true" if c == {"added": ["crates/ampoule/src/spike.rs"], "changed": ["crates/ampoule/src/lib.rs"], "deleted": []} else "false")' "$out")
ms=$(python3 -I -c 'import sys; print(round((float(sys.argv[2]) - float(sys.argv[1])) * 1000, 1))' "$t0" "$t1")
printf '{"measurement":"sandbox-task-cold","observations":[{"name":"changeset_exact","kind":"flag","value":%s},{"name":"guest_ms","kind":"number","value":%s,"unit":"ms","better":"lower"}]}\n' "$exact" "$ms"

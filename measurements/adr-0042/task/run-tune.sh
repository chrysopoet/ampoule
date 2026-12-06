#!/bin/sh
# ADR 0043: the task of ADR 0014's spike 1 in the sandbox with the Rust pack and gcc as erofs disks, with the
# guest's processors, its memory and the vendored crates' way in set by the mode `cN-mM-vV`: N processors,
# M GiB, and V either `grant` (the crates read-only over virtio-fs, as the policy's grant) or `disk` (the
# crates as an erofs disk at /vendor). Prints one ledgerbook run; exits non-zero when the guest fails.
set -eu
how=$1
cpus=${how#c}; cpus=${cpus%%-*}
mem=${how#*-m}; mem=${mem%%-*}
vend=${how##*-v}
case "$cpus$mem" in *[!0-9]*|"") cpus="" ;; esac
case $vend in grant|disk) ;; *) cpus="" ;; esac
[ -n "$cpus" ] || { echo "usage: run-tune.sh cN-mM-vgrant|vdisk" >&2; exit 2; }
H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
gcc=/nix/store/2ga8y6mc459zx4n7khd21r2yazlrxzzx-gcc-wrapper-16.2.0/bin
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
test_='CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=$?; tail -20 /tmp/log >&2; exit $s'
work=$(mktemp -d /tmp/spike-tune.XXXXXX)
trap 'rm -rf "$work"' EXIT
policy=$work/policy.toml
printf 'image_digest = "c5441fb9071153127f3cc240d00cc9c4106c6370c9cdd69bab16f535f7a8538d"\nmemory_mib = %s\ncpus = %s\n' $((mem * 1024)) "$cpus" > "$policy"
disks=/tmp/spike-disks/rust.erofs:/tmp/spike-disks/gcc.erofs
mounts="mkdir -p /toolchains/rust /nix/store && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /nix/store"
if [ "$vend" = grant ]; then
    printf '\n[[grants]]\nhost = "/tmp/ampoule-bench/task/vendor"\nguest = "/vendor"\naccess = "ro"\n' >> "$policy"
else
    disks=$disks:/tmp/spike-disks/vendor.erofs
    mounts="$mounts && mkdir -p /vendor && mount -t erofs -o ro /dev/vdc /vendor"
fi
script="$mounts && export PATH=/toolchains/rust/bin:$gcc:\$PATH && $edit && $test_"
out=$work/out.json
(cd "$H/task" && AMPOULE_SPIKE_DISKS=$disks DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$policy" --timeout 10m -- sh -c "$script") > "$out"
exact=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)
c = d["changeset"]
print("true" if c == {"added": ["crates/ampoule/src/spike.rs"], "changed": ["crates/ampoule/src/lib.rs"], "deleted": []} else "false")' "$out")
peak=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("usage", {}).get("peak_memory_bytes") or 0)' "$out")
printf '{"measurement":"sandbox-task-tune","observations":[{"name":"changeset_exact","kind":"flag","value":%s},{"name":"guest_peak_memory","kind":"number","value":%s,"unit":"bytes","better":"lower"}]}\n' "$exact" "$peak"

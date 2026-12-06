#!/bin/sh
# ADR 0044: reading one 2 GiB file in the guest, from a read-only grant over virtio-fs (`grant`) or from the
# same folder as an erofs disk (`disk`, /tmp/spike-disks/big.erofs from /tmp/spike-big with mkfs.erofs).
# Prints one ledgerbook run; exits non-zero when the guest fails. The disk needs the spike runner.
set -eu
how=$1
H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
work=$(mktemp -d /tmp/spike-big-run.XXXXXX)
trap 'rm -rf "$work"' EXIT
printf 'image_digest = "c5441fb9071153127f3cc240d00cc9c4106c6370c9cdd69bab16f535f7a8538d"\nmemory_mib = 2048\ncpus = 4\n' > "$work/policy.toml"
case $how in
grant)
    printf '\n[[grants]]\nhost = "/tmp/spike-big"\nguest = "/big"\naccess = "ro"\n' >> "$work/policy.toml"
    disks=""; script="cat /big/big.bin > /dev/null" ;;
disk)
    disks=/tmp/spike-disks/big.erofs
    script="mkdir -p /big && mount -t erofs -o ro /dev/vda /big && cat /big/big.bin > /dev/null" ;;
*) echo "usage: run-big.sh grant|disk" >&2; exit 2 ;;
esac
(cd "$H/task" && ${disks:+env AMPOULE_SPIKE_DISKS=$disks} env DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$work/policy.toml" --timeout 5m -- sh -c "$script") > "$work/out.json"
python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)' "$work/out.json"
printf '{"measurement":"sandbox-read-big","observations":[{"name":"guest_ok","kind":"flag","value":true}]}\n'

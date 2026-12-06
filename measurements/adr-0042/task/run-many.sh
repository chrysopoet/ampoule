#!/bin/sh
# ADR 0044: reading every file of a folder of 10,000 files of 400 KB (3.8 GiB) in the guest, from a
# read-only grant over virtio-fs (`grant`) or from the same folder as an erofs disk (`disk`:
# /tmp/spike-disks/many.img, written from /tmp/spike-many/data by ampoule-erofs). Prints one
# ledgerbook run; exits non-zero when the guest fails. Needs the runner of the spike branch
# (`AMPOULE_BIN`, by default /tmp/spike-target/release/ampoule), which attaches raw disks.
set -eu
how=$1
H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/tmp/spike-target/release/ampoule}
work=$(mktemp -d /tmp/spike-many-run.XXXXXX)
trap 'rm -rf "$work"' EXIT
printf 'image_digest = "c5441fb9071153127f3cc240d00cc9c4106c6370c9cdd69bab16f535f7a8538d"\nmemory_mib = 2048\ncpus = 4\n' > "$work/policy.toml"
case $how in
grant)
    printf '\n[[grants]]\nhost = "/tmp/spike-many/data"\nguest = "/many"\naccess = "ro"\n' >> "$work/policy.toml"
    disks=""; script="find /many -type f | xargs cat > /dev/null" ;;
disk)
    disks=/tmp/spike-disks/many.img
    script="mkdir -p /many && mount -t erofs -o ro /dev/vda /many && find /many -type f | xargs cat > /dev/null" ;;
*) echo "usage: run-many.sh grant|disk" >&2; exit 2 ;;
esac
(cd "$H/task" && ${disks:+env AMPOULE_SPIKE_DISKS=$disks} env DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$work/policy.toml" --timeout 10m -- sh -c "$script") > "$work/out.json"
python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)' "$work/out.json"
printf '{"measurement":"sandbox-read-many","observations":[{"name":"guest_ok","kind":"flag","value":true}]}\n'

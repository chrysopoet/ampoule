#!/bin/sh
# potion ADR w5p3, the Python criterion: a root made of potion's packs alone, with no guest image,
# on the case-sensitive volume of step 4b (/tmp/potion-cs-mnt, its setup.sh mounts it), because
# both packs hold names that differ only in case:
#   /                  the userland pack, potion-apk 2026.12.15, digest b5c1afc2...10d6fb (step 4b's install)
#   /usr/local/python  the Python pack, potion-python 3.13.18 (install_only_stripped), digest 9cfb37c8...bc03 (install.toml's)
#   /work              hello.py
# Each pack must be in its folder and have its pinned digest. Packed by carboy.
#   sh make-root.sh   -> /tmp/potion-cs-mnt/root-6/ and /tmp/potion-step-6/root.img
set -eu
C=.
P=/tmp/potion-step-4b/prog-target/release/userland-docker
V=/tmp/potion-cs-mnt
for pack in "$V/userland /tmp/potion-step-4b/store b5c1afc2273f734a1e0b0d67114d502242608203ff561dd6fcc0772f1e10d6fb" \
            "$V/step-6/python /tmp/potion-step-6/store 9cfb37c84395c922c60c5125baa353a0f8d53ba6c63315bc1a81e165e399bc03"; do
  set -- $pack
  got=$("$P" keep --store "$2" --folder "$1")
  case $got in *"\"digest\":\"$3\""*) ;; *) echo "make-root: $1 is not $3: $got" >&2; exit 1 ;; esac
done
R=$V/root-6
rm -rf "$R" && mkdir -p /tmp/potion-step-6
cp -cR "$V/userland" "$R"
mkdir -p "$R/tmp" "$R/root" "$R/work" "$R/usr/local"
cp -cR "$V/step-6/python/." "$R/usr/local/"
cat > "$R/work/hello.py" <<'PY'
import ctypes, hashlib, json, math, sqlite3, ssl, sys, zlib
db = sqlite3.connect(":memory:")
row = db.execute("select 6 * 7").fetchone()[0]
print("python", ".".join(map(str, sys.version_info[:3])), row, int(math.sqrt(1764)),
      hashlib.sha256(zlib.decompress(zlib.compress(b"potion"))).hexdigest()[:8],
      json.dumps({"ssl": ssl.OPENSSL_VERSION.split()[0]}), ctypes.sizeof(ctypes.c_void_p))
PY
cd "$C/${BELLJAR_ROOT:-../belljar}"
cargo build --release --quiet --example measure
target/release/examples/measure pack "$R" /tmp/potion-step-6/root.img

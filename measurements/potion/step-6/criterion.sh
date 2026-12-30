#!/bin/sh
# potion ADR w5p3, the Python criterion, in a belljar world whose root is make-root.sh's image of
# potion's userland and Python packs, with no guest image: python runs a script that uses its C
# extensions (ctypes, hashlib, math, sqlite3, ssl, zlib), and pip answers its version. Exits 0
# only when every answer is the expected one.
set -eu
B=${BELLJAR_BIN:-belljar}
rm -f /tmp/potion-step-6/world.layer
out=$("$B" run --image /tmp/potion-step-6/root.img --layer /tmp/potion-step-6/world.layer -- \
  /tmp/potion-cs-mnt/root-6/usr/bin/dash -c '
export HOME=/root PATH=/usr/local/python/bin:/usr/bin:/bin
cd /work
python3 hello.py
python3 -m pip --version | cut -d" " -f1-2' 2>/dev/null)
pip=$(ls /tmp/potion-cs-mnt/root-6/usr/local/python/lib/python3.13/site-packages | sed -n 's/^pip-\(.*\)\.dist-info$/\1/p')
want="python 3.13.18 42 42 $(printf potion | shasum -a 256 | cut -c1-8) {\"ssl\": \"OpenSSL\"} 8
pip $pip"
[ "$out" = "$want" ] || { printf 'got:\n%s\nwant:\n%s\n' "$out" "$want" >&2; exit 1; }

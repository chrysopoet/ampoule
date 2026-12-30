#!/bin/sh
# potion ADR c3wr, the Node criterion, in a belljar world whose root is make-root.sh's image of
# potion's userland and Node packs, with no guest image: node runs a script, and npm and npx answer
# their version. Exits 0 only when every answer is the expected one.
set -eu
B=${BELLJAR_BIN:-belljar}
rm -f /tmp/potion-step-5/world.layer
out=$("$B" run --image /tmp/potion-step-5/root.img --layer /tmp/potion-step-5/world.layer -- \
  /tmp/potion-cs-mnt/root-5/usr/bin/dash -c '
export HOME=/root PATH=/usr/local/bin:/usr/bin:/bin
cd /work
node hello.js
npm --version
npx --version' 2>/dev/null)
npm=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' /tmp/potion-cs-mnt/root-5/usr/local/lib/node_modules/npm/package.json)
want="node v26.14.0 42
$npm
$npm"
[ "$out" = "$want" ] || { printf 'got:\n%s\nwant:\n%s\n' "$out" "$want" >&2; exit 1; }

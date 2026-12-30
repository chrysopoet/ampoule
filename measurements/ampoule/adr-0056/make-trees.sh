#!/bin/sh
# Makes the generated workspaces of the start measurement, once: /tmp/ampoule-0056/ws-N with N files
# of 64 bytes, 100 to a folder, each a workroom workspace. A tree already there is kept.
set -eu
for n in 10000 100000 1000000; do
    ws=/tmp/ampoule-0056/ws-$n
    [ -f "$ws/.made" ] && continue
    rm -rf "$ws"
    python3 -I -c '
import os, sys
root, n = sys.argv[1], int(sys.argv[2])
for i in range(n):
    d = os.path.join(root, "d%04d" % (i // 100))
    if i % 100 == 0:
        os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, "f%03d.txt" % (i % 100)), "w") as f:
        f.write("x" * 64)
' "$ws" "$n"
    touch "$ws/.made"
done

#!/bin/sh
# Makes the two folders of the readdir measurement, once, in /tmp/lk-readdir: `empty` with 100000
# empty files and `full` with 100000 files of 64 bytes, 100 to a folder level (flat for `empty`,
# so one listing holds them all). A folder already made is kept.
set -eu
root=/tmp/lk-readdir
for kind in empty full; do
    dir=$root/$kind
    [ -f "$dir/.made" ] && continue
    rm -rf "$dir"
    mkdir -p "$dir"
    python3 -I -c '
import os, sys
d, kind = sys.argv[1], sys.argv[2]
for i in range(100000):
    with open(os.path.join(d, "f%06d" % i), "w") as f:
        if kind == "full":
            f.write("x" * 64)
' "$dir" "$kind"
    touch "$dir/.made"
done

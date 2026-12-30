#!/bin/sh
# Makes the files of the single-file read measurement, once: /tmp/ampoule-fileread/single/{1k,1m,100m,1g}
# of random bytes, and reads each once so the host's cache holds them. A file already there is kept.
set -eu
d=/tmp/ampoule-fileread/single
mkdir -p "$d"
make() { [ -f "$d/$1" ] || dd if=/dev/urandom of="$d/$1" bs="$2" count="$3" 2>/dev/null; cat "$d/$1" >/dev/null; }
make 1k 1024 1
make 1m 1048576 1
make 100m 1048576 100
make 1g 1048576 1024

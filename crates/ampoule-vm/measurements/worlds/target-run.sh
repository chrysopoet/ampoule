#!/bin/sh
set -eu
script=crates/ampoule-vm/measurements/worlds/target-build.sh
case $1 in
native)
    output=$(env -i PATH="$TARGET_DIR/darwin/go/bin:/usr/bin:/bin" TMPDIR="$TARGET_DIR" HOME="$TARGET_DIR" sh "$script")
    ;;
vm)
    output=$(smolvm machine run --image debian:trixie-slim --cpus 4 --mem 4096 \
        -v "$TARGET_DIR/linux:/compiler:ro" -- /bin/sh -ec "export PATH=/compiler/go/bin:/usr/bin:/bin
$(cat "$script")")
    ;;
belljar)
    output=$("$CLI_TEST" --ignored --nocapture --exact vm::target_receipts::linux_arm64)
    printf '%s\n' "$output" | grep -q '^test result: ok. 1 passed; 0 failed;'
    ;;
*) exit 2 ;;
esac
printf '%s\n' "$output" | awk '
/^TARGET / && NF==4 {
    if ($2 !~ /^[0-9a-f]{64}$/ || $3 !~ /^[0-9a-f]{64}$/ || $4 !~ /^[0-9a-f]{64}$/ || $3==$4) exit 1
    print "{\"deps\":\"" $2 "\",\"normal\":\"" $3 "\",\"control\":\"" $4 "\"}"
    n++
}
END { if (n != 1) exit 1 }'

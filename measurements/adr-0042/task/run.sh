#!/bin/sh
# ADR 0042: the task of ADR 0014's spike 1, with the packs mounted (virtio-fs) or copied into the
# guest's memory first. Modes: host and sandbox (the 4 GiB run of /tmp/ampoule-bench/task/run-packs.sh),
# mount-8g, disk-8g and erofs-8g (the packs as read-only ext4 and erofs disks, a spike), ram-8g (the packs copied to /tmp/tc, the Zig scripts pointed at the copy), copy-8g (only the
# copy). Prints one ledgerbook run; exits non-zero when the guest fails.
set -eu
how=$1
T=/tmp/ampoule-bench/task; H=/tmp/ampoule-bench/home
A=${AMPOULE_BIN:-/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/target/release/ampoule}
D=/Users/sebastian.pawlak/Documents/dev/chrysopoet/src/repos/ampoule/src/measurements/adr-0042/task
P=$D/policy-8g.toml
edit='echo "// spike" >> crates/ampoule/src/lib.rs && echo "pub fn spike() {}" > crates/ampoule/src/spike.rs'
copy='mkdir -p /tmp/tc && cp -a /toolchains/rust /tmp/tc/rust && cp -a /toolchains/zig /tmp/tc/zig && sed -i "s#/toolchains/zig#/tmp/tc/zig#g" /tmp/tc/zig/bin/*'
test_='CARGO_TARGET_DIR=/tmp/target CARGO_HOME=/tmp/cargo cargo test --workspace --offline --locked -q >/tmp/log 2>&1; s=$?; tail -20 /tmp/log >&2; exit $s'
case $how in
docker-tmpfs|docker-disk|docker-zig) exec "$D/run-docker.sh" "$how" ;;
nix-docker|nix-docker-start|nix-host) exec "$D/run-nix.sh" "$how" ;;
apple) exec "$D/run-apple.sh" ;;
host|sandbox) exec "$T/run-packs.sh" "$how" ;;
disk-8g)
    # The packs as read-only ext4 disks (the spike's `AMPOULE_SPIKE_DISKS`), mounted where the mount had them.
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rust.img:/tmp/spike-disks/zig.img
    script="mkdir -p /toolchains/rust /toolchains/zig && mount -t ext4 -o ro /dev/vda /toolchains/rust && mount -t ext4 -o ro /dev/vdb /toolchains/zig && export PATH=/toolchains/rust/bin:/toolchains/zig/bin:\$PATH && $edit && $test_" ;;
erofs-8g)
    # The same as disk-8g, with erofs images (uncompressed, from `mkfs.erofs` of erofs-utils in a container).
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rust.erofs:/tmp/spike-disks/zig.erofs
    script="mkdir -p /toolchains/rust /toolchains/zig && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /toolchains/zig && export PATH=/toolchains/rust/bin:/toolchains/zig/bin:\$PATH && $edit && $test_" ;;
erofsrs-8g)
    # The same as erofs-8g, with images written by rust-fs-erofs 0.6.0 (built in a container) instead of mkfs.erofs.
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rs/rust.a.erofs:/tmp/spike-disks/rs/zig.a.erofs
    script="mkdir -p /toolchains/rust /toolchains/zig && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /toolchains/zig && export PATH=/toolchains/rust/bin:/toolchains/zig/bin:\$PATH && $edit && $test_" ;;
gcc-8g)
    # The Rust pack and, in place of the Zig pack, gcc 16.2.0 from nixpkgs: its closure (27 store paths, 410 MB) as one
    # erofs disk mounted at /nix/store, where the wrapper's paths point.
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rust.erofs:/tmp/spike-disks/gcc.erofs
    gcc=/nix/store/2ga8y6mc459zx4n7khd21r2yazlrxzzx-gcc-wrapper-16.2.0/bin
    script="mkdir -p /toolchains/rust /nix/store && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /nix/store && export PATH=/toolchains/rust/bin:$gcc:\$PATH && $edit && $test_" ;;
clang-8g)
    # As gcc-8g, with clang 21.1.8 from nixpkgs (its closure: 48 store paths, 2.1 GB) as the C compiler.
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rust.erofs:/tmp/spike-disks/clang.erofs
    clang=/nix/store/n8yp2is1iz1l675a1ab3wsycicncrdv7-clang-wrapper-21.1.8/bin
    script="mkdir -p /toolchains/rust /nix/store && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /nix/store && export PATH=/toolchains/rust/bin:$clang:\$PATH && $edit && $test_" ;;
wolfigcc-8g)
    # As gcc-8g, with gcc 16.2.0 of Wolfi's packages (gcc, binutils, glibc-dev, linux-headers and what they need: 25
    # packages, 536 MB, written as one erofs disk at /toolchains/gcc) used through a sysroot, the way a pack would be.
    P=$D/policy-disk.toml
    export AMPOULE_SPIKE_DISKS=/tmp/spike-disks/rust.erofs:/tmp/spike-disks/wolfigcc.erofs
    wrap='for t in cc:gcc c++:g++ ar:ar ranlib:ranlib; do n=${t%%:*}; b=${t#*:}; f=""; case $b in gcc|g++) f="--sysroot=/toolchains/gcc";; esac; printf "#!/bin/sh\nLD_LIBRARY_PATH=/toolchains/gcc/usr/lib exec /toolchains/gcc/usr/bin/%s %s \"\$@\"\n" $b "$f" > /tmp/w/$n; chmod +x /tmp/w/$n; done'
    script="mkdir -p /toolchains/rust /toolchains/gcc /tmp/w && mount -t erofs -o ro /dev/vda /toolchains/rust && mount -t erofs -o ro /dev/vdb /toolchains/gcc && $wrap && export PATH=/toolchains/rust/bin:/tmp/w:/toolchains/gcc/usr/bin:\$PATH && $edit && $test_" ;;
mount-8g) script="$edit && $test_" ;;
ram-8g) script="$copy && export PATH=/tmp/tc/rust/bin:/tmp/tc/zig/bin:\$PATH && $edit && $test_" ;;
copy-8g) script="$copy" ;;
*) echo "usage: run.sh host|sandbox|apple|gcc-8g|nix-docker|nix-docker-start|nix-host|docker-tmpfs|docker-disk|docker-zig|mount-8g|disk-8g|erofs-8g|erofsrs-8g|ram-8g|copy-8g" >&2; exit 2 ;;
esac
out=$(mktemp)
(cd "$H/task" && DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib HOME=$H "$A" --json vm run --workspace "$H/task" --policy "$P" --timeout 10m -- sh -c "$script") > "$out"
exact=$(python3 -I -c '
import json, sys
d = json.load(open(sys.argv[1]))
if d["outcome"]["exit"] != {"code": 0}:
    sys.stderr.write(d["outcome"]["stderr"]); sys.exit(1)
c = d["changeset"]
print("true" if c == {"added": ["crates/ampoule/src/spike.rs"], "changed": ["crates/ampoule/src/lib.rs"], "deleted": []} or sys.argv[2] == "copy-8g" else "false")' "$out" "$how") || { rm -f "$out"; exit 1; }
rm -f "$out"
printf '{"measurement":"sandbox-task-ram","observations":[{"name":"changeset_exact","kind":"flag","value":%s}]}\n' "$exact"

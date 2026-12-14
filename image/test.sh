#!/bin/sh
# Tests of the image scripts. Needs Docker and cargo. By default it tests the digest script and the
# lock checks, which take seconds. With `--build` it also builds the image twice and checks the pinned digest, and that a
# changed input stops the build, which takes minutes and the network (the local 30-minute group).
set -u
here=$(cd "$(dirname "$0")" && pwd)
pass=0
fail=0
scratch=$(mktemp -d)
trap 'chmod -R u+w "${scratch:?}" 2>/dev/null; rm -rf "${scratch:?}"' EXIT

ok() { pass=$((pass + 1)); printf 'ok   %s\n' "$1"; }
bad() { fail=$((fail + 1)); printf 'FAIL %s\n' "$1"; }
check() { # name, then a command that must succeed
    name=$1; shift
    if "$@" >/dev/null 2>&1; then ok "$name"; else bad "$name"; fi
}
same() { [ "$1" = "$2" ]; }
differ() { [ "$1" != "$2" ]; }

digest() { "$here/digest" "$1"; }

# ---- the digest of a folder: its rules are tested in Rust (crates/ampoule-image); here, that the
# script runs it.

a=$scratch/a
mkdir -p "$a/dir"
printf one > "$a/one"; printf two > "$a/dir/two"
da=$(digest "$a")
check "the digest is 64 hex digits" sh -c "printf %s $da | grep -Eq '^[0-9a-f]{64}$'"
check "the digest of a folder that is not there is refused" sh -c "! $here/digest $scratch/none"

# ---- the lock checks, which the build makes before it fetches or builds anything

printf 'builder-image x\nsurprise 1\n' > "$scratch/lock"
check "a lock entry of an unknown kind is refused" sh -c "! AMPOULE_IMAGE_LOCK=$scratch/lock $here/build"
check "a missing lock is refused" sh -c "! AMPOULE_IMAGE_LOCK=$scratch/none $here/build"
sed '/^epoch/d' "$here/lock" > "$scratch/lock"
check "a lock with no epoch is refused" sh -c "! AMPOULE_IMAGES=$scratch/no-epoch AMPOULE_IMAGE_LOCK=$scratch/lock $here/build"

# ---- arguments, refused before anything is fetched (one image, no variants)

check "an argument to the build is refused" sh -c "! AMPOULE_IMAGES=$scratch/v1 $here/build rust"
check "pinning with no package is refused" sh -c "! $here/lock-packages"
check "a package name with a shell character is refused" sh -c "! AMPOULE_IMAGE_LOCK=$scratch/none $here/lock-packages 'a;b'"
cp "$here/lock" "$scratch/lock-mini"
printf 'minirootfs aarch64 https://example.invalid/x 00\n' >> "$scratch/lock-mini"
check "the old minirootfs kind is refused" sh -c "! AMPOULE_IMAGE_LOCK=$scratch/lock-mini $here/build"

# ---- the products the build mounts, read from the manifests

mkdir -p "$scratch/repos/a/src/crates/a-core" "$scratch/repos/b/src/crates/b-core" "$scratch/repos/c/src/crates/c-core"
printf '[dependencies]\nb = { path = "../../../../b/src/crates/b-core" }\n' > "$scratch/repos/a/src/crates/a-core/Cargo.toml"
printf '[dependencies]\nc = { path = "../../../../c/src/crates/c-core" }\n' > "$scratch/repos/b/src/crates/b-core/Cargo.toml"
printf '[package]\nname = "c-core"\n' > "$scratch/repos/c/src/crates/c-core/Cargo.toml"
found=$(. "$here/lib.sh"; path_products "$scratch/repos" "$scratch/repos/a/src/crates" | tr '\n' ' ')
check "the products are those the manifests name, and those they name in turn" same "$found" "b c "
found=$(. "$here/lib.sh"; path_products "$here/../../.." "$here/../crates" | tr '\n' ' ')
check "ampoule's own list holds belljar and carboy" sh -c "printf %s '$found' | grep -q belljar && printf %s '$found' | grep -q carboy"

# ---- the build

if [ "${1:-}" = "--build" ]; then
    images=$scratch/images
    arch=$(uname -m); [ "$arch" = arm64 ] && arch=aarch64
    export AMPOULE_IMAGES=$images
    first=$("$here/build" 2>"$scratch/first.log") && ok "the image builds and is the pinned one" || { bad "the image builds and is the pinned one"; tail -5 "$scratch/first.log"; }
    second=$(AMPOULE_IMAGES=$scratch/images2 "$here/build" 2>"$scratch/second.log") && ok "it builds again, from nothing" || bad "it builds again, from nothing"
    check "two builds give the same digest" same "$(basename "$(dirname "${first:-x}")")" "$(basename "$(dirname "${second:-y}")")"
    check "the folder's digest is its name" same "$(digest "$first")" "$(basename "$(dirname "$first")")"
    check "the agent is in the image" test -x "$first/usr/bin/ampoule-agent"
    check "the image has glibc's loader and busybox" sh -c "test -e '${first:-x}/usr/lib/ld-linux-aarch64.so.1' -o -e '${first:-x}/lib/ld-linux-aarch64.so.1' -o -e '${first:-x}/usr/lib/ld-linux-x86-64.so.2'; test -x '${first:-x}/usr/bin/busybox'"
    check "the image keeps no log of its install and no device node" sh -c "test ! -e '${first:-x}/var/log/apk.log' && test -z \"\$(ls -A '${first:-x}/dev')\""
    check "the owner can read every file" sh -c "! find '${first:-x}' -type f ! -perm -u+r | grep -q ."
    check "the archive is beside the folder" test -f "$(dirname "${first:-x}")/rootfs-$arch.tar.gz"
    check "two builds give the same archive" sh -c "cmp -s '$(dirname "${first:-x}")/rootfs-$arch.tar.gz' '$(dirname "${second:-y}")/rootfs-$arch.tar.gz'"

    # A changed input stops the build and says which.
    zeros=0000000000000000000000000000000000000000000000000000000000000000
    awk -v a="$arch" -v z="$zeros" '!done && $1 == "package" && $3 == a { $5 = z; done = 1 } { print }' "$here/lock" > "$scratch/lock-bad-package"
    out=$(AMPOULE_IMAGES=$scratch/images3 AMPOULE_IMAGE_LOCK=$scratch/lock-bad-package "$here/build" 2>&1) && bad "a changed package digest stops the build" || {
        case $out in *"is not the one in"*) ok "a changed package digest stops the build, and says so" ;; *) bad "a changed package digest stops the build, and says so: $out" ;; esac; }
    if grep -q "^image-sha256 *base *$arch" "$here/lock"; then
        sed "s/^\(image-sha256  *base  *$arch \).*/\1$zeros/" "$here/lock" > "$scratch/lock-bad-image"
        out=$(AMPOULE_IMAGES=$scratch/images4 AMPOULE_IMAGE_LOCK=$scratch/lock-bad-image "$here/build" 2>&1) && bad "a different pinned image digest stops the build" || {
            case $out in *"not the pinned one"*) ok "a different pinned image digest stops the build, and says so" ;; *) bad "a different pinned image digest stops the build: $out" ;; esac; }
    else
        bad "the lock pins the base image for $arch"
    fi
fi

printf '%s passed, %s failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]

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

# ---- variants (ADR 0014), refused before anything is fetched

check "a variant the lock does not know is refused" sh -c "! AMPOULE_IMAGES=$scratch/v1 $here/build no-such-variant"
check "a variant name that is not lowercase letters, digits and - is refused" sh -c "! AMPOULE_IMAGES=$scratch/v2 $here/build 'Rust!'"
check "more than one variant is refused" sh -c "! $here/build base rust"
check "pinning packages for base is refused" sh -c "! $here/lock-packages base make"
check "pinning a variant with no package is refused" sh -c "! $here/lock-packages rust"
check "a package name with a shell character is refused" sh -c "! AMPOULE_IMAGE_LOCK=$scratch/none $here/lock-packages rust 'a;b'"

# ---- the build

if [ "${1:-}" = "--build" ]; then
    images=$scratch/images
    arch=$(uname -m); [ "$arch" = arm64 ] && arch=aarch64
    export AMPOULE_IMAGES=$images
    first=$("$here/build" 2>"$scratch/first.log") && ok "the image builds and is the pinned one" || { bad "the image builds and is the pinned one"; tail -5 "$scratch/first.log"; }
    second=$(AMPOULE_IMAGES=$scratch/images2 "$here/build" 2>"$scratch/second.log") && ok "it builds again, from nothing" || bad "it builds again, from nothing"
    check "two builds give the same digest" same "$(basename "$(dirname "${first:-x}")")" "$(basename "$(dirname "${second:-y}")")"
    check "the folder's digest is its name" same "$(digest "$first")" "$(basename "$(dirname "$first")")"
    check "the agent is in the image" test -x "$first/sbin/ampoule-agent"
    rust=$(AMPOULE_IMAGES=$images "$here/build" rust 2>"$scratch/rust.log") && ok "the rust variant builds and is the pinned one" || { bad "the rust variant builds and is the pinned one"; tail -5 "$scratch/rust.log"; }
    check "the rust variant has cargo and a C compiler" sh -c "test -x '${rust:-x}/usr/bin/cargo' && test -x '${rust:-x}/usr/bin/cc'"
    check "the rust variant keeps no log of its install" sh -c "test ! -e '${rust:-x}/var/log/apk.log'"

    # A changed input stops the build and says which.
    zeros=0000000000000000000000000000000000000000000000000000000000000000
    sed "s/^\(minirootfs  *$arch .* \)[0-9a-f]\{64\}$/\1$zeros/" "$here/lock" > "$scratch/lock-bad-base"
    out=$(AMPOULE_IMAGES=$scratch/images3 AMPOULE_IMAGE_LOCK=$scratch/lock-bad-base "$here/build" 2>&1) && bad "a changed base digest stops the build" || {
        case $out in *"is not the one in"*) ok "a changed base digest stops the build, and says so" ;; *) bad "a changed base digest stops the build, and says so: $out" ;; esac; }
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

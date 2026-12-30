#!/bin/sh
# potion ADR n5rb, the userland's criterion: mounts step 4b's case-sensitive volume and its install
# world, makes the root of potion's packs if it is missing, and builds and signs the release belljar
# (the checkout) once with the hypervisor entitlement, so no run pays for either.
set -e
C=.
A=$C/${BELLJAR_ROOT:-../belljar}
sh "$C/measurements/potion/step-4b/setup.sh"
test -f /tmp/potion-step-4c/root.img || sh "$C/measurements/potion/step-4c/make-root.sh" >/dev/null
(cd "$A" && cargo build --release --quiet -p belljar-cli)
codesign -s - -f --entitlements "$A/.cargo/hypervisor.entitlements" "$A/target/release/belljar" 2>/dev/null

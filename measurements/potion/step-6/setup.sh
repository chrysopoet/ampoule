#!/bin/sh
# potion ADR w5p3, the Python criterion: mounts step 4b's case-sensitive volume, makes the root of
# potion's packs if it is missing, and builds and signs the release belljar (the checkout) once
# with the hypervisor entitlement, so no run pays for either. Run it once before the spec: the
# spec's digest of the image is read before its setup runs.
set -e
C=.
A=$C/${BELLJAR_ROOT:-../belljar}
sh "$C/measurements/potion/step-4b/setup.sh"
test -f /tmp/potion-step-6/root.img || sh "$C/measurements/potion/step-6/make-root.sh" >/dev/null
(cd "$A" && cargo build --release --quiet -p belljar-cli)
codesign -s - -f --entitlements "$A/.cargo/hypervisor.entitlements" "$A/target/release/belljar" 2>/dev/null

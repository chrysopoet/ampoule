#!/bin/sh
# potion ADR 0009: a case-sensitive APFS volume of 8 GiB (sparse) at /tmp/potion-cs-mnt, for the
# install folders; made and mounted once, and kept mounted for the build gate.
set -e
if ! mount | grep -q ' on /private/tmp/potion-cs-mnt '; then
  test -f /tmp/potion-cs.sparseimage || hdiutil create -size 8g -type SPARSE -fs "Case-sensitive APFS" -volname potioncs /tmp/potion-cs >/dev/null 2>&1
  mkdir -p /tmp/potion-cs-mnt
  hdiutil attach -nobrowse -mountpoint /tmp/potion-cs-mnt /tmp/potion-cs.sparseimage >/dev/null 2>&1
fi
mkdir -p /tmp/potion-cs-mnt/tmp /tmp/potion-step-4b/store
# The one-off install world: Wolfi's base image of 2026-12-11 with wget, which the plan's script uses.
docker image inspect potion-docker-world:2026-12-11 >/dev/null 2>&1 || printf 'FROM cgr.dev/chainguard/wolfi-base@sha256:3a97cc2ccbb589a53d256882949da5ec51d043b5c832c8ceeea7e48c732a00ee\nRUN apk add --no-cache wget\n' | docker build -q -t potion-docker-world:2026-12-11 - >/dev/null
# The same world for x86_64 (potion ADR n5rb, the x86_64 set), an amd64 container emulated on Apple
# silicon; built only when a run asks for it (X86_64=1).
if [ "${X86_64:-}" = 1 ]; then
  docker image inspect potion-docker-world:2026-12-11-amd64 >/dev/null 2>&1 || printf 'FROM --platform=linux/amd64 cgr.dev/chainguard/wolfi-base@sha256:3a97cc2ccbb589a53d256882949da5ec51d043b5c832c8ceeea7e48c732a00ee\nRUN apk add --no-cache wget\n' | docker build --platform linux/amd64 -q -t potion-docker-world:2026-12-11-amd64 - >/dev/null
fi

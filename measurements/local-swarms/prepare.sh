#!/bin/sh
# Prepares the fork-cost specs, from the repository's root: builds the harness and ampoule's
# runner, signs the runner with the hypervisor entitlement, links the userland pack, the models
# and llama-server into /tmp/local-swarms-run, and attaches the fixed-size sparse disk image the
# kept state lies on. Running it again changes nothing that is already in place.
#
# Set, or keep the defaults:
#   SWARM_PACK         potion's userland pack image
#   SWARM_MODEL_4B     Qwen3-4B Q4_K_M, SHA-256 7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5
#   SWARM_MODEL_8B     Qwen3-8B Q4_K_M, SHA-256 d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785
#   SWARM_LLAMA_SERVER llama-server
set -eu
run=/tmp/local-swarms-run
pack=${SWARM_PACK:-$HOME/.chrysopoet/ampoule/toolchains/027b303f64152f3bcee159eb1e686c45c8e484bab6612ebdfcc4863543195165/pack.img}
model4=${SWARM_MODEL_4B:-$HOME/.chrysopoet/sandboxlab/build/gpu/rootfs/models/qwen3-4b.gguf}
model8=${SWARM_MODEL_8B:-$run/download/Qwen3-8B-Q4_K_M.gguf}
server=${SWARM_LLAMA_SERVER:-$(command -v llama-server || echo "$HOME/.cr8/llama.cpp/llama-server")}

(cd measurements/local-swarms/fork-cost && cargo build --release -q --bin fork-cost && cargo build --release -q -p ampoule-belljar --bin ampoule-belljar-runner)
mkdir -p "$run/models"
cp measurements/local-swarms/fork-cost/target/release/ampoule-belljar-runner "$run/ampoule-belljar-runner"
codesign -s - -f --entitlements crates/ampoule-belljar/hypervisor.entitlements "$run/ampoule-belljar-runner" 2>/dev/null
ln -sf "$pack" "$run/pack.img"
ln -sf "$model4" "$run/models/qwen3-4b-q4_k_m.gguf"
ln -sf "$model8" "$run/models/qwen3-8b-q4_k_m.gguf"
ln -sf "$server" "$run/llama-server"
for m in "$run/models/"*.gguf; do test -s "$m" || { echo "prepare: $m is missing" >&2; exit 1; }; done
if ! mount | grep -q " on /private$run/disk "; then
  test -f "$run/swarmdisk.sparseimage" || hdiutil create -quiet -size 53g -type SPARSE -fs APFS -volname swarmdisk "$run/swarmdisk.sparseimage"
  mkdir -p "$run/disk"
  hdiutil attach -quiet -nobrowse -mountpoint "$run/disk" "$run/swarmdisk.sparseimage"
fi

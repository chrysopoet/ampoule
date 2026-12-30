#!/bin/sh
# Builds the timing harness twice: BEFORE from the pre-cancel commit, AFTER from the current checkout.
# Usage: make-harness.sh BEFORE_CHECKOUT AFTER_CHECKOUT BUILD_DIR
# Each checkout's source is laid out where ampoule's own path dependencies expect it, so a checkout is
# the product's `src` directory (its sibling `sequester` is found the same way).
set -eu
before="$1"; after="$2"; out="$3"
here=$(cd "$(dirname "$0")" && pwd)
mk() { # DIR SRC FEATURE
  mkdir -p "$1/src"
  cp "$here/harness/main.rs" "$1/src/main.rs"
  cat > "$1/Cargo.toml" <<TOML
[package]
name = "erofs-write"
version = "0.0.0"
edition = "2021"
publish = false

[workspace]

[features]
before = []

[dependencies]
ampoule-erofs = { path = "$2/crates/ampoule-erofs" }
ampoule-sandbox = { path = "$2/crates/ampoule-sandbox" }
TOML
}
mk "$out/before" "$before" 1
mk "$out/after" "$after" 0
(cd "$out/before" && cargo build --release --features before -q)
(cd "$out/after" && cargo build --release -q)
echo "$out/before/target/release/erofs-write"
echo "$out/after/target/release/erofs-write"

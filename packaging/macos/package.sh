#!/usr/bin/env bash
# Package signed macOS ARM64 release binaries for ampoule and generate SHA256SUMS + Homebrew formula.
#
# Layout of ampoule-<version>-aarch64-apple-darwin.tar.gz:
#   bin/ampoule
#   bin/ampoule-hook
#   libexec/ampoule-belljar-runner   (signed with com.apple.security.hypervisor entitlement)
#   libexec/ampoule-cell
#   share/ampoule/hypervisor.entitlements
#   README.md
#   LICENSE-MIT
#   LICENSE-APACHE
#
# Signing:
#   Defaults to ad-hoc signing (`-`) with embedded hypervisor entitlements.
#   Set AMPOULE_SIGN_IDENTITY="Developer ID Application: ..." (or pass --identity) for Developer ID
#   signing with hardened runtime and timestamps.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION=""
OUT_DIR="$ROOT/dist"
IDENTITY="${AMPOULE_SIGN_IDENTITY:--}"
REPO="chrysopoet/ampoule"
SKIP_BUILD=0

usage() {
    cat <<'EOF'
Usage: packaging/macos/package.sh [OPTIONS]

Options:
  --version VER      Release version without leading v (default: workspace version in Cargo.toml)
  --out DIR          Output directory for tarball, SHA256SUMS and Formula/ampoule.rb (default: dist)
  --identity ID      codesign identity (default: $AMPOULE_SIGN_IDENTITY or `-` for ad-hoc)
  --repo OWNER/NAME  GitHub repository for release download URL (default: chrysopoet/ampoule)
  --skip-build       Package existing target/release binaries without invoking cargo build
  -h, --help         Show this help
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --version) VERSION="$2"; shift 2 ;;
        --out) OUT_DIR="$2"; shift 2 ;;
        --identity) IDENTITY="$2"; shift 2 ;;
        --repo) REPO="$2"; shift 2 ;;
        --skip-build) SKIP_BUILD=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "package.sh: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

[ "$(uname -s)" = "Darwin" ] || { echo "package.sh: macOS only" >&2; exit 2; }
[ "$(uname -m)" = "arm64" ] || { echo "package.sh: Apple silicon (arm64) only" >&2; exit 2; }

if [ -z "$VERSION" ]; then
    VERSION="$(awk -F'"' '/^\[workspace\.package\]/{in_pkg=1} in_pkg && /^version *=/{print $2; exit}' "$ROOT/Cargo.toml")"
fi
[ -n "$VERSION" ] || { echo "package.sh: could not determine version from Cargo.toml" >&2; exit 1; }

TARGET_TRIPLE="aarch64-apple-darwin"
ARCHIVE_STEM="ampoule-${VERSION}-${TARGET_TRIPLE}"
ARCHIVE_NAME="${ARCHIVE_STEM}.tar.gz"
ENTITLEMENTS="$ROOT/crates/ampoule-belljar/hypervisor.entitlements"
[ -f "$ENTITLEMENTS" ] || { echo "package.sh: missing $ENTITLEMENTS" >&2; exit 1; }

if [ "$SKIP_BUILD" -eq 0 ]; then
    echo "==> Building release binaries for ampoule ${VERSION} (${TARGET_TRIPLE})"
    (
        cd "$ROOT"
        CARGO_NET_GIT_FETCH_WITH_CLI="${CARGO_NET_GIT_FETCH_WITH_CLI:-true}" \
            cargo build --release --locked \
                --bin ampoule \
                --bin ampoule-hook \
                --bin ampoule-belljar-runner \
                --bin ampoule-cell
    )
fi

BIN_DIR="$ROOT/target/release"
for bin in ampoule ampoule-hook ampoule-belljar-runner ampoule-cell; do
    [ -x "$BIN_DIR/$bin" ] || { echo "package.sh: missing built binary $BIN_DIR/$bin" >&2; exit 1; }
done

STAGE_PARENT="$(mktemp -d)"
trap 'rm -rf "$STAGE_PARENT"' EXIT
STAGE="$STAGE_PARENT/$ARCHIVE_STEM"

mkdir -p "$STAGE/bin" "$STAGE/libexec" "$STAGE/share/ampoule"
install -m 0755 "$BIN_DIR/ampoule" "$STAGE/bin/ampoule"
install -m 0755 "$BIN_DIR/ampoule-hook" "$STAGE/bin/ampoule-hook"
install -m 0755 "$BIN_DIR/ampoule-belljar-runner" "$STAGE/libexec/ampoule-belljar-runner"
install -m 0755 "$BIN_DIR/ampoule-cell" "$STAGE/libexec/ampoule-cell"
install -m 0644 "$ENTITLEMENTS" "$STAGE/share/ampoule/hypervisor.entitlements"
install -m 0644 "$ROOT/README.md" "$STAGE/README.md"
install -m 0644 "$ROOT/LICENSE-MIT" "$STAGE/LICENSE-MIT"
install -m 0644 "$ROOT/LICENSE-APACHE" "$STAGE/LICENSE-APACHE"

SIGN_EXTRA=()
if [ "$IDENTITY" != "-" ] && printf '%s' "$IDENTITY" | grep -q "Developer ID"; then
    SIGN_EXTRA=(--options runtime --timestamp)
fi

sign_bin() {
    local path="$1"
    local ident="$2"
    local ent="${3:-}"
    local cmd=(codesign -s "$IDENTITY" -i "$ident" -f)
    if [ "${#SIGN_EXTRA[@]}" -gt 0 ]; then
        cmd+=("${SIGN_EXTRA[@]}")
    fi
    if [ -n "$ent" ]; then
        cmd+=(--entitlements "$ent")
    fi
    cmd+=("$path")
    "${cmd[@]}"
}

echo "==> Signing binaries (identity: $IDENTITY)"
sign_bin "$STAGE/bin/ampoule" "ampoule"
sign_bin "$STAGE/bin/ampoule-hook" "ampoule-hook"
sign_bin "$STAGE/libexec/ampoule-belljar-runner" "ampoule-belljar-runner" "$ENTITLEMENTS"
sign_bin "$STAGE/libexec/ampoule-cell" "ampoule-cell"

echo "==> Verifying signatures, architecture, and hypervisor entitlement"
for path in \
    "$STAGE/bin/ampoule" \
    "$STAGE/bin/ampoule-hook" \
    "$STAGE/libexec/ampoule-belljar-runner" \
    "$STAGE/libexec/ampoule-cell"
do
    file "$path" | grep -q "arm64" || { echo "package.sh: $path is not arm64" >&2; exit 1; }
    codesign --verify --strict "$path"
done

ENT_XML="$(codesign -d --entitlements - --xml "$STAGE/libexec/ampoule-belljar-runner" 2>/dev/null)"
printf '%s' "$ENT_XML" | grep -q "com.apple.security.hypervisor" || {
    echo "package.sh: com.apple.security.hypervisor entitlement missing on ampoule-belljar-runner" >&2
    exit 1
}

mkdir -p "$OUT_DIR/Formula"
ARCHIVE_PATH="$OUT_DIR/$ARCHIVE_NAME"
COPYFILE_DISABLE=1 tar -czf "$ARCHIVE_PATH" -C "$STAGE_PARENT" "$ARCHIVE_STEM"

SHA256="$(shasum -a 256 "$ARCHIVE_PATH" | awk '{print $1}')"
printf '%s  %s\n' "$SHA256" "$ARCHIVE_NAME" > "$OUT_DIR/SHA256SUMS"

cat > "$OUT_DIR/Formula/ampoule.rb" <<EOF
class Ampoule < Formula
  desc "Local hardware-isolated Linux process VM and native sandbox for coding agents"
  homepage "https://github.com/${REPO}"
  url "https://github.com/${REPO}/releases/download/v${VERSION}/${ARCHIVE_NAME}"
  sha256 "${SHA256}"
  license any_of: ["MIT", "Apache-2.0"]

  depends_on :macos
  depends_on arch: :arm64

  def install
    bin.install "bin/ampoule", "bin/ampoule-hook"
    libexec.install "libexec/ampoule-belljar-runner", "libexec/ampoule-cell"
    pkgshare.install "share/ampoule/hypervisor.entitlements"
    doc.install "README.md"
  end

  def caveats
    <<~EOS
      ampoule's VM sandbox uses Apple's Hypervisor.framework via:
        #{libexec}/ampoule-belljar-runner

      The first VM run downloads and caches ampoule's Linux userland pack.
      Verify readiness in any Git repository with:
        ampoule ready vm --dir .
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/ampoule --version")
    assert_match version.to_s, shell_output("#{bin}/ampoule-hook --version")
    entitlements = shell_output("codesign -d --entitlements - --xml #{libexec}/ampoule-belljar-runner 2>&1")
    assert_match "com.apple.security.hypervisor", entitlements
    assert_match "ready", shell_output("#{bin}/ampoule ready native --json")
  end
end
EOF

echo "==> Packaged:"
echo "  archive:  $ARCHIVE_PATH"
echo "  sha256:   $SHA256"
echo "  checksum: $OUT_DIR/SHA256SUMS"
echo "  formula:  $OUT_DIR/Formula/ampoule.rb"

#!/usr/bin/env bash
# Package signed macOS ARM64 release binaries for poet-sandbox and generate SHA256SUMS + Homebrew formula.
#
# Layout of poet-sandbox-<version>-aarch64-apple-darwin.tar.gz:
#   bin/poet-sandbox
#   bin/poet-sandbox-hook
#   libexec/poet-sandbox-vm-runner   (signed with com.apple.security.hypervisor entitlement)
#   libexec/poet-sandbox-cell
#   share/poet-sandbox/hypervisor.entitlements
#   README.md
#   LICENSE-MIT
#   LICENSE-APACHE
#
# Signing:
#   Defaults to ad-hoc signing (`-`) with embedded hypervisor entitlements.
#   Set POET_SANDBOX_SIGN_IDENTITY="Developer ID Application: ..." (or pass --identity) for Developer ID
#   signing with hardened runtime and timestamps.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
VERSION=""
OUT_DIR="$ROOT/dist"
IDENTITY="${POET_SANDBOX_SIGN_IDENTITY:-${AMPOULE_SIGN_IDENTITY:--}}"
REPO="chrysopoet/sandbox"
SKIP_BUILD=0

usage() {
    cat <<'EOF'
Usage: packaging/macos/package.sh [OPTIONS]

Options:
  --version VER      Release version without leading v (default: workspace version in Cargo.toml)
  --out DIR          Output directory for tarball, SHA256SUMS and Formula/poet-sandbox.rb (default: dist)
  --identity ID      codesign identity (default: $POET_SANDBOX_SIGN_IDENTITY or `-` for ad-hoc)
  --repo OWNER/NAME  GitHub repository for release download URL (default: chrysopoet/sandbox)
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
ARCHIVE_STEM="poet-sandbox-${VERSION}-${TARGET_TRIPLE}"
ARCHIVE_NAME="${ARCHIVE_STEM}.tar.gz"
ENTITLEMENTS="$ROOT/crates/poet-sandbox-engine/hypervisor.entitlements"
[ -f "$ENTITLEMENTS" ] || { echo "package.sh: missing $ENTITLEMENTS" >&2; exit 1; }

if [ "$SKIP_BUILD" -eq 0 ]; then
    echo "==> Building release binaries for poet-sandbox ${VERSION} (${TARGET_TRIPLE})"
    (
        cd "$ROOT"
        CARGO_NET_GIT_FETCH_WITH_CLI="${CARGO_NET_GIT_FETCH_WITH_CLI:-true}" \
            cargo build --release --locked \
                --bin poet-sandbox \
                --bin poet-sandbox-hook \
                --bin poet-sandbox-vm-runner \
                --bin poet-sandbox-cell
    )
fi

BIN_DIR="$ROOT/target/release"
for bin in poet-sandbox poet-sandbox-hook poet-sandbox-vm-runner poet-sandbox-cell; do
    [ -x "$BIN_DIR/$bin" ] || { echo "package.sh: missing built binary $BIN_DIR/$bin" >&2; exit 1; }
done

STAGE_PARENT="$(mktemp -d)"
trap 'rm -rf "$STAGE_PARENT"' EXIT
STAGE="$STAGE_PARENT/$ARCHIVE_STEM"

mkdir -p "$STAGE/bin" "$STAGE/libexec" "$STAGE/share/poet-sandbox"
install -m 0755 "$BIN_DIR/poet-sandbox" "$STAGE/bin/poet-sandbox"
install -m 0755 "$BIN_DIR/poet-sandbox-hook" "$STAGE/bin/poet-sandbox-hook"
install -m 0755 "$BIN_DIR/poet-sandbox-vm-runner" "$STAGE/libexec/poet-sandbox-vm-runner"
install -m 0755 "$BIN_DIR/poet-sandbox-cell" "$STAGE/libexec/poet-sandbox-cell"
install -m 0644 "$ENTITLEMENTS" "$STAGE/share/poet-sandbox/hypervisor.entitlements"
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
sign_bin "$STAGE/bin/poet-sandbox" "poet-sandbox"
sign_bin "$STAGE/bin/poet-sandbox-hook" "poet-sandbox-hook"
sign_bin "$STAGE/libexec/poet-sandbox-vm-runner" "poet-sandbox-vm-runner" "$ENTITLEMENTS"
sign_bin "$STAGE/libexec/poet-sandbox-cell" "poet-sandbox-cell"

echo "==> Verifying signatures, architecture, and hypervisor entitlement"
for path in \
    "$STAGE/bin/poet-sandbox" \
    "$STAGE/bin/poet-sandbox-hook" \
    "$STAGE/libexec/poet-sandbox-vm-runner" \
    "$STAGE/libexec/poet-sandbox-cell"
do
    file "$path" | grep -q "arm64" || { echo "package.sh: $path is not arm64" >&2; exit 1; }
    codesign --verify --strict "$path"
done

ENT_XML="$(codesign -d --entitlements - --xml "$STAGE/libexec/poet-sandbox-vm-runner" 2>/dev/null)"
printf '%s' "$ENT_XML" | grep -q "com.apple.security.hypervisor" || {
    echo "package.sh: com.apple.security.hypervisor entitlement missing on poet-sandbox-vm-runner" >&2
    exit 1
}

mkdir -p "$OUT_DIR/Formula"
ARCHIVE_PATH="$OUT_DIR/$ARCHIVE_NAME"
COPYFILE_DISABLE=1 tar -czf "$ARCHIVE_PATH" -C "$STAGE_PARENT" "$ARCHIVE_STEM"

SHA256="$(shasum -a 256 "$ARCHIVE_PATH" | awk '{print $1}')"
printf '%s  %s\n' "$SHA256" "$ARCHIVE_NAME" > "$OUT_DIR/SHA256SUMS"

cat > "$OUT_DIR/Formula/poet-sandbox.rb" <<EOF
class PoetSandbox < Formula
  desc "Local hardware-isolated Linux process VM and native sandbox for coding agents"
  homepage "https://github.com/${REPO}"
  url "https://github.com/${REPO}/releases/download/v${VERSION}/${ARCHIVE_NAME}"
  sha256 "${SHA256}"
  license any_of: ["MIT", "Apache-2.0"]

  depends_on :macos
  depends_on arch: :arm64

  def install
    bin.install "bin/poet-sandbox", "bin/poet-sandbox-hook"
    libexec.install "libexec/poet-sandbox-vm-runner", "libexec/poet-sandbox-cell"
    pkgshare.install "share/poet-sandbox/hypervisor.entitlements"
    doc.install "README.md"
  end

  def caveats
    <<~EOS
      poet-sandbox's VM sandbox uses Apple's Hypervisor.framework via:
        #{libexec}/poet-sandbox-vm-runner

      The first VM run downloads and caches poet-sandbox's Linux userland pack.
      Verify readiness in any Git repository with:
        poet-sandbox ready vm --dir .
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/poet-sandbox --version")
    assert_match version.to_s, shell_output("#{bin}/poet-sandbox-hook --version")
    entitlements = shell_output("codesign -d --entitlements - --xml #{libexec}/poet-sandbox-vm-runner 2>&1")
    assert_match "com.apple.security.hypervisor", entitlements
    assert_match "ready", shell_output("#{bin}/poet-sandbox ready native --json")
  end
end
EOF

echo "==> Packaged:"
echo "  archive:  $ARCHIVE_PATH"
echo "  sha256:   $SHA256"
echo "  checksum: $OUT_DIR/SHA256SUMS"
echo "  formula:  $OUT_DIR/Formula/poet-sandbox.rb"

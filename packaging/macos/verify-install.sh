#!/usr/bin/env bash
# End-to-end verification of a packaged macOS ARM64 poet-sandbox release tarball (and optional Homebrew
# formula install): checks code signatures, hypervisor entitlement, symlinked/libexec helper
# discovery, and a timed zero-config `poet-sandbox run -- <cmd>` completing under 60 seconds.
set -euo pipefail

TARBALL=""
FORMULA=""
REUSE_IMAGES=0
MAX_SECS=60

usage() {
    cat <<'EOF'
Usage: packaging/macos/verify-install.sh --tarball PATH [OPTIONS]

Options:
  --tarball PATH   Path to poet-sandbox-<ver>-aarch64-apple-darwin.tar.gz (required)
  --formula PATH   Optional Formula/poet-sandbox.rb to verify via local Homebrew install
  --reuse-images   Pre-populate the isolated HOME with cached userland images from the host HOME
                   (simulates warm network / offline verification)
  --max-secs N     Maximum allowed seconds for first-run `poet-sandbox run` (default: 60)
  -h, --help       Show this help
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --tarball) TARBALL="$2"; shift 2 ;;
        --formula) FORMULA="$2"; shift 2 ;;
        --reuse-images|--reuse-packs) REUSE_IMAGES=1; shift ;;
        --max-secs) MAX_SECS="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "verify-install.sh: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

[ -n "$TARBALL" ] && [ -f "$TARBALL" ] || { echo "verify-install.sh: --tarball PATH is required" >&2; exit 2; }
TARBALL="$(cd "$(dirname "$TARBALL")" && pwd)/$(basename "$TARBALL")"

ORIG_HOME="$HOME"
WORK="$(mktemp -d)"
TEMP_TAP_DIR=""
TEMP_TAP_NAME=""
INSTALLED_BREW_FORMULA=0

cleanup() {
    if [ "$INSTALLED_BREW_FORMULA" -eq 1 ]; then
        HOMEBREW_NO_AUTO_UPDATE=1 brew uninstall --force poet-sandbox >/dev/null 2>&1 || true
    fi
    if [ -n "$TEMP_TAP_NAME" ]; then
        HOMEBREW_NO_AUTO_UPDATE=1 brew untrust --formula "${TEMP_TAP_NAME}/poet-sandbox" >/dev/null 2>&1 || true
    fi
    if [ -n "$TEMP_TAP_DIR" ] && [ -d "$TEMP_TAP_DIR" ]; then
        rm -rf "$TEMP_TAP_DIR"
    fi
    for sid_file in "$WORK"/home-*/.chrysopoet/poet-sandbox/store-id "$WORK"/home-*/.chrysopoet/ampoule/store-id; do
        [ -f "$sid_file" ] || continue
        local sid
        sid="$(cat "$sid_file")"
        security delete-generic-password -s poet-sandbox -a "${sid}/receipt-key-rfc10073" >/dev/null 2>&1 || true
        security delete-generic-password -s ampoule -a "${sid}/receipt-key-rfc10073" >/dev/null 2>&1 || true
    done
    rm -rf "$WORK"
}
trap cleanup EXIT

run_install_checks() {
    local label="$1"
    local sandbox_bin="$2"
    local hook_bin="$3"
    local runner_bin="$4"
    local cell_bin="$5"

    echo "==> [$label] Verifying signatures and hypervisor entitlement"
    for b in "$sandbox_bin" "$hook_bin" "$runner_bin" "$cell_bin"; do
        [ -x "$b" ] || { echo "[$label] missing executable: $b" >&2; exit 1; }
        codesign --verify --strict "$b"
    done
    codesign -d --entitlements - --xml "$runner_bin" 2>/dev/null | grep -q "com.apple.security.hypervisor" || {
        echo "[$label] missing com.apple.security.hypervisor on $runner_bin" >&2
        exit 1
    }

    local test_home="$WORK/home-$label"
    local proj="$WORK/proj-$label"
    mkdir -p "$test_home" "$proj"
    if [ "$REUSE_IMAGES" -eq 1 ]; then
        for src_dir in "$ORIG_HOME/.chrysopoet/poet-sandbox/images" "$ORIG_HOME/.chrysopoet/ampoule/images"; do
            if [ -d "$src_dir" ]; then
                mkdir -p "$test_home/.chrysopoet/poet-sandbox"
                ln -s "$src_dir" "$test_home/.chrysopoet/poet-sandbox/images"
                break
            fi
        done
    fi

    git -C "$proj" init -q
    git -C "$proj" config user.email "verify@example.com"
    git -C "$proj" config user.name "Verify"
    printf 'initial\n' > "$proj/README.md"
    git -C "$proj" add README.md
    git -C "$proj" commit -q -m "initial"

    echo "==> [$label] Checking CLI versions and readiness"
    HOME="$test_home" "$sandbox_bin" --version
    HOME="$test_home" "$hook_bin" --version
    HOME="$test_home" "$sandbox_bin" ready native --json >/dev/null
    HOME="$test_home" "$sandbox_bin" ready vm --dir "$proj" --json >/dev/null || true

    echo "==> [$label] Running timed zero-config poet-sandbox run + receipt verify + diff + apply"
    local t0 t1 elapsed
    t0="$(python3 -c 'import time; print(time.time())')"
    (
        cd "$proj"
        HOME="$test_home" "$sandbox_bin" --json run -- sh -c 'echo "hello from packaged poet-sandbox" > greeting.txt' \
            | HOME="$test_home" "$sandbox_bin" receipt verify >/dev/null
        HOME="$test_home" "$sandbox_bin" diff | grep -q "hello from packaged poet-sandbox"
        HOME="$test_home" "$sandbox_bin" apply --yes
    )
    t1="$(python3 -c 'import time; print(time.time())')"
    elapsed="$(python3 -c "print(f'{$t1 - $t0:.2f}')")"

    grep -q "hello from packaged poet-sandbox" "$proj/greeting.txt" || {
        echo "[$label] applied greeting.txt missing expected contents" >&2
        exit 1
    }
    python3 -c "import sys; sys.exit(0 if ($t1 - $t0) < $MAX_SECS else 1)" || {
        echo "[$label] elapsed ${elapsed}s exceeded limit ${MAX_SECS}s" >&2
        exit 1
    }
    echo "==> [$label] PASS (${elapsed}s < ${MAX_SECS}s)"
}

echo "==> Extracting tarball $TARBALL"
EXTRACT="$WORK/extracted"
mkdir -p "$EXTRACT"
tar -xzf "$TARBALL" -C "$EXTRACT"
STAGE_DIR="$(find "$EXTRACT" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
[ -n "$STAGE_DIR" ] || { echo "verify-install.sh: empty tarball" >&2; exit 1; }

# Verify via symlinked bin/ (mirrors Homebrew /usr/local/bin or /opt/homebrew/bin symlinks).
LINK_BIN="$WORK/linked-bin"
mkdir -p "$LINK_BIN"
ln -s "$STAGE_DIR/bin/poet-sandbox" "$LINK_BIN/poet-sandbox"
ln -s "$STAGE_DIR/bin/poet-sandbox-hook" "$LINK_BIN/poet-sandbox-hook"

run_install_checks "tarball-symlink" \
    "$LINK_BIN/poet-sandbox" \
    "$LINK_BIN/poet-sandbox-hook" \
    "$STAGE_DIR/libexec/poet-sandbox-vm-runner" \
    "$STAGE_DIR/libexec/poet-sandbox-cell"

if [ -n "$FORMULA" ]; then
    command -v brew >/dev/null || { echo "verify-install.sh: brew not found" >&2; exit 1; }
    echo "==> Verifying Homebrew formula install via disposable local tap"
    BREW_REPO="$(brew --repository)"
    TEMP_TAP_NAME="chrysopoet/verify-$$"
    TEMP_TAP_DIR="${BREW_REPO}/Library/Taps/chrysopoet/homebrew-verify-$$"
    mkdir -p "$TEMP_TAP_DIR/Formula"
    sed "s|url \"https://[^\"]*\"|url \"file://${TARBALL}\"|" "$FORMULA" > "$TEMP_TAP_DIR/Formula/poet-sandbox.rb"
    HOMEBREW_NO_AUTO_UPDATE=1 brew uninstall --force poet-sandbox >/dev/null 2>&1 || true
    if brew trust --help >/dev/null 2>&1; then
        HOMEBREW_NO_AUTO_UPDATE=1 brew trust --formula "${TEMP_TAP_NAME}/poet-sandbox" >/dev/null
    fi
    INSTALLED_BREW_FORMULA=1
    HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install "${TEMP_TAP_NAME}/poet-sandbox"
    PREFIX="$(brew --prefix poet-sandbox)"
    BREW_BIN="$(brew --prefix)/bin"
    HOMEBREW_NO_AUTO_UPDATE=1 brew test "${TEMP_TAP_NAME}/poet-sandbox"
    run_install_checks "homebrew" \
        "$BREW_BIN/poet-sandbox" \
        "$BREW_BIN/poet-sandbox-hook" \
        "$PREFIX/libexec/poet-sandbox-vm-runner" \
        "$PREFIX/libexec/poet-sandbox-cell"
fi

#!/usr/bin/env bash
set -euo pipefail

# Build and package single-architecture macOS binaries for snap.
# Never builds or ships universal (fat) binaries so Apple Silicon machines
# only receive arm64 and Intel machines only receive x86_64.

usage() {
  cat <<'EOF'
Usage: package-macos.sh --target <aarch64-apple-darwin|x86_64-apple-darwin> [--out <dir>] [--skip-build]
EOF
}

TARGET=""
OUT_DIR=""
SKIP_BUILD=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      TARGET="${2:-}"
      shift 2
      ;;
    --out)
      OUT_DIR="${2:-}"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

case "$TARGET" in
  aarch64-apple-darwin) EXPECTED_LIPO_ARCH="arm64" ;;
  x86_64-apple-darwin) EXPECTED_LIPO_ARCH="x86_64" ;;
  *)
    echo "error: --target must be aarch64-apple-darwin or x86_64-apple-darwin" >&2
    exit 2
    ;;
esac

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PKG_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd -- "$PKG_DIR/../.." && pwd)"
OUT_DIR="${OUT_DIR:-$REPO_ROOT/dist/snap}"

VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$PKG_DIR/Cargo.toml" | head -n 1)"
if [[ -z "$VERSION" ]]; then
  echo "error: failed to read snap version from Cargo.toml" >&2
  exit 1
fi

cd "$REPO_ROOT"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  if ! rustup target list --installed | grep -qx "$TARGET"; then
    echo "error: rustup target '$TARGET' is not installed (run: rustup target add $TARGET)" >&2
    exit 1
  fi
  cargo build --release -p snap --target "$TARGET"
fi

BIN_PATH="$REPO_ROOT/target/$TARGET/release/snap"
if [[ ! -f "$BIN_PATH" ]]; then
  echo "error: binary not found at $BIN_PATH" >&2
  exit 1
fi

LIPO_OUT="$(lipo -info "$BIN_PATH")"
if ! grep -q "Non-fat file:" <<<"$LIPO_OUT" || ! grep -q "is architecture: $EXPECTED_LIPO_ARCH" <<<"$LIPO_OUT"; then
  echo "error: refusing fat or mismatched architecture binary: $LIPO_OUT" >&2
  exit 1
fi

mkdir -p "$OUT_DIR"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

cp "$BIN_PATH" "$STAGE_DIR/snap"
chmod 755 "$STAGE_DIR/snap"
strip -x "$STAGE_DIR/snap" || true

ARCHIVE_NAME="snap-${VERSION}-${TARGET}.tar.gz"
tar -C "$STAGE_DIR" -czf "$OUT_DIR/$ARCHIVE_NAME" snap

(
  cd "$OUT_DIR"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$ARCHIVE_NAME" > "${ARCHIVE_NAME}.sha256"
    shasum -a 256 snap-*.tar.gz > SHA256SUMS 2>/dev/null || true
  else
    sha256sum "$ARCHIVE_NAME" > "${ARCHIVE_NAME}.sha256"
    sha256sum snap-*.tar.gz > SHA256SUMS 2>/dev/null || true
  fi
)

echo "Packaged single-arch artifact: $OUT_DIR/$ARCHIVE_NAME ($EXPECTED_LIPO_ARCH)"

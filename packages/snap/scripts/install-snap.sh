#!/usr/bin/env bash
set -euo pipefail

# Install the exact single-architecture snap binary for the current macOS CPU.
# Apple Silicon (arm64) -> aarch64-apple-darwin
# Intel Mac (x86_64)    -> x86_64-apple-darwin

usage() {
  cat <<'EOF'
Usage: install-snap.sh [--version <x.y.z>] [--from-dir <dir>] [--repo <owner/repo>] [--prefix <bin-dir>] [--allow-unverified]
EOF
}

VERSION=""
FROM_DIR=""
ALLOW_UNVERIFIED=0
REPO="${SNAP_RELEASE_REPO:-iyowei/clis}"
PREFIX="${SNAP_INSTALL_PREFIX:-/usr/local/bin}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --from-dir)
      FROM_DIR="${2:-}"
      shift 2
      ;;
    --repo)
      REPO="${2:-}"
      shift 2
      ;;
    --prefix)
      PREFIX="${2:-}"
      shift 2
      ;;
    --allow-unverified)
      ALLOW_UNVERIFIED=1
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

OS_NAME="$(uname -s)"
if [[ "$OS_NAME" != "Darwin" ]]; then
  echo "error: install-snap.sh only manages single-arch macOS installs (detected $OS_NAME)" >&2
  exit 1
fi

ARCH_NAME="$(uname -m)"
case "$ARCH_NAME" in
  arm64|aarch64) TARGET="aarch64-apple-darwin"; EXPECTED_LIPO="arm64" ;;
  x86_64) TARGET="x86_64-apple-darwin"; EXPECTED_LIPO="x86_64" ;;
  *)
    echo "error: unsupported macOS architecture: $ARCH_NAME" >&2
    exit 1
    ;;
esac

if [[ -z "$VERSION" ]]; then
  SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
  CARGO_TOML="$SCRIPT_DIR/../Cargo.toml"
  if [[ -f "$CARGO_TOML" ]]; then
    VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$CARGO_TOML" | head -n 1)"
  fi
fi

if [[ -z "$VERSION" ]]; then
  echo "error: pass --version <x.y.z> when running outside the repository" >&2
  exit 1
fi

if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.][A-Za-z0-9.]+)?$ ]]; then
  echo "error: invalid --version format: $VERSION" >&2
  exit 2
fi

if [[ ! "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]]; then
  echo "error: invalid --repo format (expected owner/repo): $REPO" >&2
  exit 2
fi

ARCHIVE_NAME="snap-${VERSION}-${TARGET}.tar.gz"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if [[ -n "$FROM_DIR" ]]; then
  if [[ ! -f "$FROM_DIR/$ARCHIVE_NAME" ]]; then
    echo "error: missing local archive $FROM_DIR/$ARCHIVE_NAME" >&2
    exit 1
  fi
  cp "$FROM_DIR/$ARCHIVE_NAME" "$TMP_DIR/$ARCHIVE_NAME"
  if [[ -f "$FROM_DIR/${ARCHIVE_NAME}.sha256" ]]; then
    cp "$FROM_DIR/${ARCHIVE_NAME}.sha256" "$TMP_DIR/${ARCHIVE_NAME}.sha256"
  elif [[ "$ALLOW_UNVERIFIED" -ne 1 ]]; then
    echo "error: missing checksum $FROM_DIR/${ARCHIVE_NAME}.sha256 (pass --allow-unverified to bypass for local dev)" >&2
    exit 1
  fi
else
  TAG="snap@v${VERSION}"
  BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
  curl -fsSL "${BASE_URL}/${ARCHIVE_NAME}" -o "$TMP_DIR/$ARCHIVE_NAME"
  curl -fsSL "${BASE_URL}/${ARCHIVE_NAME}.sha256" -o "$TMP_DIR/${ARCHIVE_NAME}.sha256"
fi

if [[ -f "$TMP_DIR/${ARCHIVE_NAME}.sha256" ]]; then
  (
    cd "$TMP_DIR"
    if command -v shasum >/dev/null 2>&1; then
      shasum -a 256 -c "${ARCHIVE_NAME}.sha256"
    else
      sha256sum -c "${ARCHIVE_NAME}.sha256"
    fi
  )
elif [[ "$ALLOW_UNVERIFIED" -ne 1 ]]; then
  echo "error: checksum verification required but .sha256 file is missing" >&2
  exit 1
fi

tar -C "$TMP_DIR" -xzf "$TMP_DIR/$ARCHIVE_NAME" snap

if [[ ! -f "$TMP_DIR/snap" || -L "$TMP_DIR/snap" ]]; then
  echo "error: extracted snap artifact must be a regular non-symlink file" >&2
  exit 1
fi

LIPO_OUT="$(lipo -info "$TMP_DIR/snap")"
if ! grep -q "Non-fat file:" <<<"$LIPO_OUT" || ! grep -q "is architecture: $EXPECTED_LIPO" <<<"$LIPO_OUT"; then
  echo "error: downloaded binary does not match single arch '$EXPECTED_LIPO': $LIPO_OUT" >&2
  exit 1
fi

if [[ ! -d "$PREFIX" ]]; then
  if ! mkdir -p "$PREFIX" 2>/dev/null; then
    PREFIX="${HOME}/.local/bin"
    mkdir -p "$PREFIX"
  fi
elif [[ ! -w "$PREFIX" ]]; then
  PREFIX="${HOME}/.local/bin"
  mkdir -p "$PREFIX"
fi

install -m 755 "$TMP_DIR/snap" "$PREFIX/snap"
echo "Installed single-arch snap ($TARGET) to $PREFIX/snap"

#!/usr/bin/env bash
set -euo pipefail

# Physical release verification gate for m3f.
# Verifies freshness, single-arch purity, zero third-party dylib linkage,
# English-locale zero-CJK contract, and core JSON smoke commands.

usage() {
  cat <<'EOF'
Usage: verify-release.sh [--bin <path>] [--skip-mtime] [-h|--help]

Options:
  --bin <path>   Path to the m3f release binary (default: <repo>/target/release/m3f)
  --skip-mtime   Skip source-vs-binary mtime freshness check
  -h, --help     Show this help message
EOF
}

BIN_PATH=""
SKIP_MTIME=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bin)
      BIN_PATH="${2:-}"
      shift 2
      ;;
    --skip-mtime)
      SKIP_MTIME=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PKG_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd -- "$PKG_DIR/../.." && pwd)"
BIN_PATH="${BIN_PATH:-$REPO_ROOT/target/release/m3f}"

FAILURES=0

pass() {
  echo "[PASS] $1"
}

fail() {
  echo "[FAIL] $1" >&2
  FAILURES=$((FAILURES + 1))
}

if ! command -v python3 >/dev/null 2>&1; then
  echo "error: python3 is required to run verify-release.sh" >&2
  exit 1
fi

if [[ ! -x "$BIN_PATH" ]]; then
  fail "release binary not found or not executable: $BIN_PATH (run: cargo build --release -p m3f)"
  exit 1
fi
pass "release binary exists and is executable: $BIN_PATH"

if [[ "$SKIP_MTIME" -eq 1 ]]; then
  echo "[SKIP] mtime freshness check skipped (--skip-mtime)"
else
  if python3 - "$BIN_PATH" "$PKG_DIR" <<'PY'
import os, sys

bin_path, pkg_dir = sys.argv[1], sys.argv[2]
bin_mtime_ns = os.stat(bin_path).st_mtime_ns
newest_path, newest_ns = None, -1

for target in (os.path.join(pkg_dir, "src"), os.path.join(pkg_dir, "Cargo.toml")):
    if os.path.isfile(target):
        ns = os.stat(target).st_mtime_ns
        if ns > newest_ns:
            newest_ns, newest_path = ns, target
    elif os.path.isdir(target):
        for root, dirs, files in os.walk(target):
            dirs[:] = [d for d in dirs if d != ".DS_Store"]
            for name in files:
                if name == ".DS_Store":
                    continue
                p = os.path.join(root, name)
                ns = os.stat(p).st_mtime_ns
                if ns > newest_ns:
                    newest_ns, newest_path = ns, p

if newest_path is not None and newest_ns > bin_mtime_ns:
    print(f"stale release binary: {os.path.relpath(newest_path, pkg_dir)} newer than {bin_path}", file=sys.stderr)
    sys.exit(1)
PY
  then
    pass "release binary is fresher than src/ and Cargo.toml"
  else
    fail "stale release binary"
  fi
fi

OS_NAME="$(uname -s)"
if [[ "$OS_NAME" == "Darwin" ]]; then
  LIPO_INFO="$(lipo -info "$BIN_PATH" 2>&1 || true)"
  if [[ "$LIPO_INFO" == *"Non-fat file"* ]]; then
    pass "single-architecture Mach-O binary ($LIPO_INFO)"
  else
    fail "expected single-architecture Mach-O binary, got: $LIPO_INFO"
  fi

  NON_SYS_LIBS="$(otool -L "$BIN_PATH" | tail -n +2 | awk '{print $1}' | grep -Ev '^(/usr/lib/|/System/Library/)' || true)"
  if [[ -z "$NON_SYS_LIBS" ]]; then
    pass "zero non-system dynamic libraries linked (macOS otool -L)"
  else
    fail "unexpected non-system dylibs linked:\n$NON_SYS_LIBS"
  fi
elif [[ "$OS_NAME" == "Linux" ]]; then
  if command -v ldd >/dev/null 2>&1; then
    LDD_OUT="$(ldd "$BIN_PATH" 2>&1 || true)"
    BAD_LIBS="$(echo "$LDD_OUT" | awk '/=>/ {print $1}' | grep -Ev '^(linux-vdso\.so|libc\.so|libm\.so|libdl\.so|libpthread\.so|librt\.so|libgcc_s\.so|ld-linux)' || true)"
    if [[ -z "$BAD_LIBS" ]]; then
      pass "zero third-party shared libraries linked (Linux ldd)"
    else
      fail "unexpected shared libraries linked:\n$BAD_LIBS"
    fi
  fi
fi

# 2. Version / Help / Locale / Zero-CJK / NO_COLOR / JSON smoke checks
TMP_HOME="$(mktemp -d)"
trap 'rm -rf "$TMP_HOME"' EXIT

VER_OUT="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" --version)"
VER_SHORT="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" -V)"
if [[ -n "$VER_OUT" && "$VER_OUT" == "$VER_SHORT" ]]; then
  pass "--version and -V match ($VER_OUT)"
else
  fail "--version ($VER_OUT) != -V ($VER_SHORT)"
fi

HELP_EN="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" --help --lang en)"
HELP_EN_SHORT="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" -h --lang en)"
if [[ "$HELP_EN" == "$HELP_EN_SHORT" ]]; then
  pass "--help and -h identical"
else
  fail "--help differs from -h"
fi

if python3 - "$HELP_EN" <<'PY'
import re, sys
txt = sys.argv[1]
if re.search(r"[\u3400-\u9fff\uf900-\ufaff]", txt):
    print("CJK leak in --lang en help", file=sys.stderr)
    sys.exit(1)
if re.search(r"\x1b\[", txt):
    print("ANSI escape leak under NO_COLOR=1", file=sys.stderr)
    sys.exit(1)
PY
then
  pass "--lang en help has zero CJK and zero ANSI under NO_COLOR=1"
else
  fail "--lang en help contract violation"
fi

if HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" doctor --json --lang en | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True' ; then
  pass "doctor --json --lang en returns ok=true envelope"
else
  fail "doctor --json --lang en failed"
fi

if HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" materials --json --lang en | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("ok") is True and len(d.get("materials", [])) >= 10' ; then
  pass "materials --json --lang en returns catalog"
else
  fail "materials --json --lang en failed"
fi

if [[ "$FAILURES" -gt 0 ]]; then
  echo "verify-release.sh failed with $FAILURES failure(s)" >&2
  exit 1
fi
echo "verify-release.sh ALL PASS"

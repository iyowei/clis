#!/usr/bin/env bash
set -euo pipefail

# Physical release verification gate for mech.
# Verifies source freshness, single-arch purity, zero third-party dylib linkage,
# --help/-h symmetry, English-locale zero-CJK contract, and core JSON smoke commands.

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
PKG_DIR="$(cd -- "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd -- "$PKG_DIR/../.." && pwd)"
BIN_PATH="${1:-$REPO_ROOT/target/release/mech}"

FAILURES=0
pass() { echo "[PASS] $1"; }
fail() { echo "[FAIL] $1" >&2; FAILURES=$((FAILURES + 1)); }

if [[ ! -x "$BIN_PATH" ]]; then
  fail "release binary not found: $BIN_PATH (run: cargo build --release -p mech)"
  exit 1
fi
pass "release binary exists: $BIN_PATH"

if command -v python3 >/dev/null 2>&1; then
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
    fail "stale release binary (rebuild with: cargo build --release -p mech)"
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
    pass "zero non-system dynamic libraries linked"
  else
    fail "unexpected non-system dylibs: $NON_SYS_LIBS"
  fi
elif [[ "$OS_NAME" == "Linux" ]] && command -v ldd >/dev/null 2>&1; then
  BAD_LIBS="$(ldd "$BIN_PATH" 2>&1 | awk '/=>/ {print $1}' | grep -Ev '^(linux-vdso\.so|libc\.so|libm\.so|libdl\.so|libpthread\.so|librt\.so|libgcc_s\.so|ld-linux)' || true)"
  if [[ -z "$BAD_LIBS" ]]; then
    pass "zero third-party shared libraries linked (Linux ldd)"
  else
    fail "unexpected shared libraries: $BAD_LIBS"
  fi
fi

TMP_HOME="$(mktemp -d)"
trap 'rm -rf "$TMP_HOME"' EXIT

V1="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" --version)"
V2="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" -V)"
if [[ "$V1" == "$V2" && -n "$V1" ]]; then
  pass "--version and -V match ($V1)"
else
  fail "--version ($V1) vs -V ($V2) mismatch"
fi

H1="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" --help --lang en)"
H2="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" -h --lang en)"
if [[ "$H1" == "$H2" && -n "$H1" ]]; then
  pass "--help and -h match identically"
else
  fail "--help and -h mismatch"
fi

if command -v python3 >/dev/null 2>&1; then
  DOC_EN="$(HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" doctor --lang en)"
  if python3 - "$H1" "$DOC_EN" <<'PY'
import sys
for txt in sys.argv[1:]:
    if any('\u4e00' <= ch <= '\u9fff' for ch in txt):
        sys.exit(1)
PY
  then
    pass "zero CJK characters leaked under --lang en"
  else
    fail "CJK leaked under --lang en"
  fi
fi

if HOME="$TMP_HOME" NO_COLOR=1 "$BIN_PATH" doctor --json --lang en | grep -q '"ok":true'; then
  pass "doctor --json --lang en returns ok=true"
else
  fail "doctor --json failed"
fi

if [[ "$FAILURES" -gt 0 ]]; then
  exit 1
fi
echo "verify-release.sh ALL PASS"

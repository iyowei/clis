#!/usr/bin/env bash
set -euo pipefail

# Physical release verification gate for snap.
# Mirrors TS packages' verify-release.test.ts to prevent stale release binaries,
# accidental fat/third-party dylib linkage, English CJK leaks, and kernel oxipng leaks.

usage() {
  cat <<'EOF'
Usage: verify-release.sh [--bin <path>] [--skip-mtime] [-h|--help]

Options:
  --bin <path>   Path to the snap release binary (default: <repo>/target/release/snap)
  --skip-mtime   Skip source-vs-binary mtime freshness check (for dry-runs during active edits)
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
BIN_PATH="${BIN_PATH:-$REPO_ROOT/target/release/snap}"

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

# 1. Binary existence & freshness
if [[ ! -x "$BIN_PATH" ]]; then
  fail "release binary not found or not executable: $BIN_PATH (run: cargo build --release -p snap)"
  exit 1
fi
pass "release binary exists and is executable: $BIN_PATH"

if [[ "$SKIP_MTIME" -eq 1 ]]; then
  echo "[SKIP] mtime freshness check skipped (--skip-mtime)"
else
  if python3 - "$BIN_PATH" "$PKG_DIR" <<'PY'
import os
import sys

bin_path = sys.argv[1]
pkg_dir = sys.argv[2]
bin_mtime_ns = os.stat(bin_path).st_mtime_ns

targets = [
    os.path.join(pkg_dir, "src"),
    os.path.join(pkg_dir, "macos"),
    os.path.join(pkg_dir, "build.rs"),
    os.path.join(pkg_dir, "Cargo.toml"),
]

newest_path = None
newest_ns = -1

for target in targets:
    if os.path.isfile(target):
        ns = os.stat(target).st_mtime_ns
        if ns > newest_ns:
            newest_ns = ns
            newest_path = target
    elif os.path.isdir(target):
        for root, dirs, files in os.walk(target):
            dirs[:] = [d for d in dirs if d != ".DS_Store"]
            for name in files:
                if name == ".DS_Store":
                    continue
                p = os.path.join(root, name)
                ns = os.stat(p).st_mtime_ns
                if ns > newest_ns:
                    newest_ns = ns
                    newest_path = p

if newest_path is not None and newest_ns > bin_mtime_ns:
    rel = os.path.relpath(newest_path, pkg_dir)
    print(
        f"stale release binary: {rel} (mtime_ns={newest_ns}) is newer than {bin_path} (mtime_ns={bin_mtime_ns}); "
        "rebuild with: cargo build --release -p snap",
        file=sys.stderr,
    )
    sys.exit(1)
PY
  then
    pass "release binary mtime is up to date with packages/snap sources"
  else
    fail "release binary is stale relative to packages/snap sources"
  fi
fi

# 2. macOS single-arch & system-dylib purity
if [[ "$(uname -s)" == "Darwin" ]]; then
  LIPO_OUT="$(lipo -info "$BIN_PATH" 2>&1 || true)"
  if grep -q "Non-fat file:" <<<"$LIPO_OUT"; then
    pass "macOS single-arch verified ($LIPO_OUT)"
  else
    fail "expected single-arch Non-fat binary, got: $LIPO_OUT"
  fi

  BAD_DYLIBS="$(
    otool -L "$BIN_PATH" | tail -n +2 | awk '{print $1}' | while IFS= read -r dep; do
      case "$dep" in
        /System/Library/*|/usr/lib/*|@rpath/libswift*)
          ;;
        "")
          ;;
        *)
          echo "$dep"
          ;;
      esac
    done
  )"
  if [[ -z "$BAD_DYLIBS" ]]; then
    pass "otool -L verified 0 non-system dylibs"
  else
    fail "unexpected non-system dylibs linked:\n$BAD_DYLIBS"
  fi
fi

# 3. Live CLI checks in isolated HOME
TMP_HOME="$(mktemp -d)"
trap 'rm -rf "$TMP_HOME"' EXIT

VERSION_OUT="$(HOME="$TMP_HOME" "$BIN_PATH" --version 2>&1 || true)"
if [[ -n "$VERSION_OUT" ]] && HOME="$TMP_HOME" "$BIN_PATH" --version >/dev/null 2>&1; then
  pass "--version succeeded ($VERSION_OUT)"
else
  fail "--version failed: $VERSION_OUT"
fi

if python3 - "$BIN_PATH" "$TMP_HOME" <<'PY'
import json
import os
import re
import subprocess
import sys

bin_path = sys.argv[1]
tmp_home = sys.argv[2]
env = os.environ.copy()
env["HOME"] = tmp_home
env["NO_COLOR"] = "1"

cjk_re = re.compile(r"[\u3400-\u9FFF\uF900-\uFAFF\u3000-\u303F\uFF00-\uFFEF]")

def run_cmd(args):
    proc = subprocess.run(
        [bin_path, *args],
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=20,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"command {args} exited {proc.returncode}: {proc.stderr.strip()}")
    return proc.stdout

# 3a. --lang en --help (0 CJK)
help_out = run_cmd(["--lang", "en", "--help"])
m = cjk_re.search(help_out)
if m:
    raise RuntimeError(f"--lang en --help contains CJK character: {m.group(0)!r}")

# 3b. plugin list --lang en --json (ok=true, builtin.optimize present, 0 CJK)
plugin_out = run_cmd(["plugin", "list", "--lang", "en", "--json"])
m = cjk_re.search(plugin_out)
if m:
    raise RuntimeError(f"plugin list --lang en --json contains CJK character: {m.group(0)!r}")
plugin_json = json.loads(plugin_out)
if plugin_json.get("ok") is not True:
    raise RuntimeError(f"plugin list JSON ok != true: {plugin_json}")
plugin_ids = [p.get("id") for p in plugin_json.get("plugins", [])]
if "builtin.optimize" not in plugin_ids:
    raise RuntimeError(f"builtin.optimize missing from plugin list: {plugin_ids}")

# 3c. doctor --lang en --json (ok=true, snap-owned fields 0 CJK)
doctor_out = run_cmd(["doctor", "--lang", "en", "--json"])
doctor_json = json.loads(doctor_out)
if doctor_json.get("ok") is not True:
    raise RuntimeError(f"doctor JSON ok != true: {doctor_json}")

# Strip OS-runtime / user-filesystem fields whose values come from host environment
os_owned_keys = {
    "topWindows",
    "binaryPath",
    "canonicalBinaryPath",
    "pluginDir",
    "tccHostApp",
    "tccHostPath",
}
snap_owned = {k: v for k, v in doctor_json.items() if k not in os_owned_keys}
snap_owned_text = json.dumps(snap_owned, ensure_ascii=False)
m = cjk_re.search(snap_owned_text)
if m:
    raise RuntimeError(
        f"doctor --lang en --json snap-owned fields contain CJK character {m.group(0)!r}: {snap_owned_text}"
    )
PY
then
  pass "live CLI checks passed (--lang en --help, plugin list with builtin.optimize, doctor ok=true, 0 CJK)"
else
  fail "live CLI contract / zero-CJK verification failed"
fi

# 4. Static kernel isolation check: zero oxipng code references outside plugin/optimize.rs
if python3 - "$PKG_DIR/src" <<'PY'
import os
import re
import sys

src_dir = sys.argv[1]
allowed = os.path.normpath(os.path.join(src_dir, "plugin", "optimize.rs"))
token_re = re.compile(r"\boxipng\b")

def strip_rust_comments(text: str) -> str:
    out = []
    i = 0
    n = len(text)
    in_string = False
    block_depth = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if block_depth > 0:
            if ch == "/" and nxt == "*":
                block_depth += 1
                i += 2
            elif ch == "*" and nxt == "/":
                block_depth -= 1
                i += 2
            elif ch == "\n":
                out.append("\n")
                i += 1
            else:
                i += 1
            continue
        if in_string:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(text[i + 1])
                i += 2
                continue
            if ch == '"':
                in_string = False
            i += 1
            continue
        if ch == '"':
            in_string = True
            out.append(ch)
            i += 1
        elif ch == "/" and nxt == "/":
            while i < n and text[i] != "\n":
                i += 1
        elif ch == "/" and nxt == "*":
            block_depth = 1
            i += 2
        else:
            out.append(ch)
            i += 1
    return "".join(out)

violations = []
for root, _, files in os.walk(src_dir):
    for name in sorted(files):
        if not name.endswith(".rs"):
            continue
        path = os.path.normpath(os.path.join(root, name))
        if path == allowed:
            continue
        with open(path, "r", encoding="utf-8") as fh:
            cleaned = strip_rust_comments(fh.read())
        for lineno, line in enumerate(cleaned.splitlines(), 1):
            if token_re.search(line):
                violations.append(f"{os.path.relpath(path, src_dir)}:{lineno}: {line.strip()}")

if violations:
    print("oxipng code reference(s) leaked outside plugin/optimize.rs:", file=sys.stderr)
    for v in violations:
        print(f"  {v}", file=sys.stderr)
    sys.exit(1)
PY
then
  pass "static kernel isolation verified (0 oxipng code references outside plugin/optimize.rs)"
else
  fail "oxipng reference leaked outside packages/snap/src/plugin/optimize.rs"
fi

if [[ "$FAILURES" -gt 0 ]]; then
  echo "verify-release.sh FAILED with $FAILURES error(s)." >&2
  exit 1
fi

echo "verify-release.sh PASSED (all checks green)."

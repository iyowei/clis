# @iyowei/sweep-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/sweep-cli)](https://www.npmjs.com/package/@iyowei/sweep-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/sweep-cli)](https://www.npmjs.com/package/@iyowei/sweep-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fsweep-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/README.zh-CN.md)

A general-purpose, workspace-level multi-toolchain cleaner (`sweep`): scan multiple roots in one pass for Node.js, Rust, Python, Java, C/C++ build artifacts and caches, OS junk files, and your own custom rules; preview first with sizes, then safely move to trash or delete in bulk.

This CLI is a thin interactive and rendering shell over the programmable API package [`@iyowei/sweep`](https://www.npmjs.com/package/@iyowei/sweep). For programmatic use inside scripts, editors, or automation pipelines, import `@iyowei/sweep` directly.

## Requirements

- **Dual runtime**: Bun when available, Node.js (`>= 22.18.0`) otherwise (identical behavior; Bun starts faster; see [ADR 0006](https://github.com/iyowei/clis/blob/main/docs/adrs/0006-dual-runtime-bun-first.md)).
- **Zero third-party runtime dependencies**: built-in `node:` / `bun:` modules only, including cross-platform trash channels (see [ADR 0003](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0003-zero-runtime-deps.md) and [ADR 0023](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0023-zero-dep-cross-platform-trash.md)).
- **Cross-platform**: macOS, Linux, and Windows (see [ADR 0007](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0007-platform-portability.md)). Native trash paths are continuously verified across `macos-latest`, `ubuntu-latest`, and `windows-latest` CI runners (`trash-platform.test.ts`).

## Installation

### 1. Homebrew (macOS / Linux)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime:

```shell
brew install iyowei/tap/sweep
```

### 2. One-click script (no Node / Bun prerequisite)

Automatically picks existing `bun` or `node >= 22.18.0`, or installs an isolated private Bun runtime. Supports custom remote URLs via `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `SWEEP_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
  | sh

# with custom remote URLs
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
  | sh \
    -s -- \
    --installer-url \
      https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.sh \
    --bun-url \
      https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download \
    --registry \
      https://registry.npmmirror.com
```

**Windows (PowerShell)**:

```powershell
# default
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:SWEEP_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:SWEEP_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:SWEEP_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun
bunx @iyowei/sweep-cli

# with node
npx @iyowei/sweep-cli
```

### 4. Global install (npm / bun)

```shell
npm install -g @iyowei/sweep-cli
bun install -g @iyowei/sweep-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build
chmod +x packages/sweep-cli/bin/sweep packages/sweep-cli/bin/sweep.mjs
ln -sf "$PWD/packages/sweep-cli/bin/sweep" ~/.local/bin/sweep
```

Or define a shell alias pointing to the launcher:

```shell
alias sweep="/path/to/clis/packages/sweep-cli/bin/sweep"
```

**Windows** (PowerShell):

```powershell
# Build once with bun, then add the package bin directory to user PATH
$bin = "$env:USERPROFILE\tools\clis\packages\sweep-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

- **Bun or Node**: the source launcher (`bin/sweep` / `bin/sweep.cmd`) automatically picks Bun when available and falls back to Node.js (`>= 22.18.0`) using built artifacts (`bun install && bun run build`).

## Usage

```shell
# Preview: scan configured roots, list targets with sizes and actions; nothing is touched
sweep

# Execute cleanup after reviewing the preview (moves to trash or deletes per config)
sweep --yes

# Also include suspected install trees in the batch (skipped by default; never relaxes safety guards)
sweep --yes --force

# Add ad-hoc exclusions by directory name (repeatable, merged with config)
sweep --exclude my-kits --exclude archive

# Clean only paths matching the whitelist (repeatable, merged with config)
sweep --include my-workspace

# Interactive setup wizard to create a v2 config
sweep init

# Write a complete best-practice v2 config non-interactively (all 6 presets + default guardrails)
sweep init --default

# Losslessly migrate a v1 config (auto-backs up before writing)
sweep migrate

# Show the config source, resolved path, and file status actually in effect
sweep config

# Override config file path (takes precedence over SWEEP_CONFIG)
sweep --config /abs/path/to/config.json

# Inspect or persist display language (system | en | zh; defaults to system)
sweep lang
sweep lang en
sweep --lang en

# Print version / help
sweep --version
sweep --help
```

> Subcommands `sweep update` (`--check`) and `sweep uninstall` (`--dry-run`, `--keep-config`, `-y/--yes`, `--json`) are also available for self-upgrade and full clean removal across Homebrew, standalone script, and package managers. Display language defaults to `system` (detecting your OS UI language) and can be customized independently via `sweep lang <system|en|zh>` (`~/.config/sweep/lang.json` / `%APPDATA%\sweep\lang.json`), `--lang <system|en|zh>`, or `SWEEP_LANG` / `CLIS_LANG`.

On interactive terminals, the header displays the active runtime (e.g. `bun 1.4.5`); non-TTY output omits it and disables ANSI color (also honoring `NO_COLOR` and `TERM=dumb`).

## Exit codes

- `0`: success (preview, empty result, `init`, `migrate`, `config`, `lang`, `update`, `uninstall`, `--version`, `--help`).
- `1`: failure (removal or trash failure, batch abort, whole-batch guard rejection, skipped/unattempted targets, missing config in non-TTY mode, broken/unmigratable config, or invalid arguments).
- `130`: cancelled by user during scan or cleanup (`Ctrl+C` / `SIGINT`; emits `{ ok: false, error: { code: "CANCELLED", message } }` on `stderr` in `--json` mode).

## Configuration (v2)

Config path resolution priority: `--config <path>` > `SWEEP_CONFIG` > platform default:

- **macOS / Linux**: `$XDG_CONFIG_HOME/sweep/config.json` (when `$XDG_CONFIG_HOME` is an absolute path; falls back to `~/.config/sweep/config.json`)
- **Windows**: `%APPDATA%\sweep\config.json` (falls back to `%USERPROFILE%\AppData\Roaming\sweep\config.json`)

```json
{
  "version": 2,
  "roots": ["/Users/you/workspace"],
  "presets": {
    "node": {},
    "rust": {},
    "python": {},
    "java": {},
    "cpp": {},
    "os-junk": {}
  },
  "rules": [
    {
      "name": "stale-logs",
      "kind": "file",
      "match": "*.log",
      "olderThanDays": 14
    }
  ]
}
```

### Core config rules ([ADR 0022](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0022-config-v2-presets-and-rules.md))

- **`roots`**: scan roots (deduplicated by realpath; filesystem roots such as `/`, `C:\`, `\`, `\\srv\share\`, and `\\?\UNC\...` are hard-rejected). Omitting `roots` defaults to `[realpath(os.homedir())]`; explicitly setting `"roots": []` is rejected (`CONFIG_CORRUPT_SHAPE`) to prevent silent empty scans. Delete/trash execution requires every root and its ancestor chain to be symlink-free (including `/tmp` and `/var` on macOS).
- **32 built-in home-directory guardrails (`DEFAULT_EXCLUDE`)**: omitting `exclude` applies 32 cross-platform exclusions covering package/version managers (`.bun`, `.npm`, `.pnpm-store`, `.yarn`, `.nvm`, `nvm`, `.fnm`, `.volta`, `.asdf`, `.n`), editors (`.vscode`, `.vscode-insiders`, `.vscode-server`, `.cursor`, `.antigravity`), system/app data (`Library`, `.local`, `.config`, `.cache`, `.claude`), trash bins (`.Trash`, `Trash`, `$Recycle.Bin`), Windows app roots (`AppData`, `scoop`), and language toolchain caches (`.cargo`, `.rustup`, `.m2`, `.gradle`, `.conda`, `.pyenv`, `.uv`). Writing `exclude` explicitly (including `[]`) overrides defaults.
- **6 built-in presets (`presets`) with mandatory project anchoring**:
  - **Key presence activates** a preset: **`enabled` fields are strictly forbidden** (`CONFIG_CORRUPT_SHAPE`), and unknown preset keys are rejected. Default action is `"delete"`, overridable per preset with `"action": "trash" | "delete"`; per-preset `exclude` / `include` only tighten scope.
  - `node`: `node_modules` directory anchored by sibling `package.json` (plus install-tree semantic classification).
  - `rust`: `target` directory anchored by sibling `Cargo.toml`.
  - `python`: `.venv` / `venv` (anchored by sibling `pyproject.toml` / `requirements.txt` or inner `pyvenv.cfg`), plus `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`.
  - `java`: Maven `target` (sibling `pom.xml`) and Gradle `.gradle` / `build` (sibling `build.gradle*` or `settings.gradle*`). `~/.gradle` at home root stays protected by `DEFAULT_EXCLUDE`; only real project-level `.gradle` with Gradle anchors is eligible when `java` is active and not explicitly excluded.
  - `cpp`: `build` / `cmake-build-*` anchored by sibling `CMakeLists.txt` or inner `CMakeCache.txt`.
  - `os-junk`: regular files `.DS_Store`, `Thumbs.db`, `ehthumbs.db`, `ehthumbs_vista.db` only (**never** matches `desktop.ini`, `.directory`, or `._*`).
- **Custom `rules`**:
  - Fields: `name`, `kind` (`"file" | "dir" | "any"`), `match` (exact name or simple `*`/`?` glob; hard-rejects empty strings, `.`, `..`, `.git`, `*`, `**`, wildcard-only patterns, path separators, and control chars), `action?` (**defaults to `"trash"`**), `olderThanDays?` (positive number checked against `lstat.mtimeMs`), and optional local `exclude` / `include`.
  - Multi-source collisions on the same realpath deduplicate conservatively: **`"trash"` always wins over `"delete"`**.

### Initialization, migration, and structured summary ([ADR 0024](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0024-cli-init-migrate-and-summary-display.md))

- **First run with no config**:
  - **TTY**: launches the `sweep init` wizard automatically; on the run where a config was just written, cleanup is forced to **preview-only** even if `--yes` was passed.
  - **Non-TTY**: **never blocks, never falls back to scanning home or `cwd`, and never accepts `--yes`**, exiting `1` immediately with guidance to run `sweep init`, `sweep init --default`, or `--config <path>`.
- **`sweep init --default`**: writes the complete best-practice v2 config (home root, all 6 presets including `os-junk`, 32 built-in guardrails). Enforces symlink-free config path checks and refuses silent overwrite in non-TTY mode.
- **Lossless migration (`sweep migrate` or automatic on `sweep`)**:
  - Triggered when the new path is absent while the legacy path (`sweep-node-modules/config.json`) exists, or when an existing config has `version < 2` (or omits `version`).
  - Always creates a pre-write backup `<source-filename>.YYYYMMDD_HHMMSS.modified` in the source config directory and writes the migrated file atomically; aborts immediately if backup fails.
  - Maps v1 strictly to `presets: { node: {} }`, **never silently enabling new presets** (`rust` / `python` / `java` / `cpp` / `os-junk`) and printing a neutral hint instead.
  - In TTY mode, prompts for confirmation before writing; in non-TTY mode, auto-migrates only when 100% lossless and exits `1` on unknown fields, future versions, or corrupt shapes.
- **Structured summary display**: after `init`, `init --default`, or `migrate` writes disk, the terminal displays a compact `▍ SWEEP` summary (config path, roots, active presets with `[DELETE]` / `[TRASH]`, custom rules with retention days, global exclude count, and copy-pasteable view/edit commands for the current platform: `sweep config` / `cat` / `Get-Content` / `${EDITOR:-vi}` / `open -e` / `notepad`); raw JSON is never dumped to stdout.

## Safety guardrails & zero-dependency trash

> One-line philosophy: when anything is uncertain, do not delete.

- **Preview by default**: `--yes` is required to execute any cleanup; `--force` only releases suspected install trees and never relaxes guard invariants or cross-device protection.
- **Zero-dependency cross-platform trash that never downgrades to permanent delete ([ADR 0023](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0023-zero-dep-cross-platform-trash.md))**:
  - **macOS**: `/usr/bin/trash -s <path>` (absolute path); falls back to `/usr/bin/osascript` via `on run argv` (never string-interpolates paths) if `/usr/bin/trash` is absent.
  - **Linux**: pure TypeScript Freedesktop XDG Trash 1.0 (`$XDG_DATA_HOME/Trash` or `~/.local/share/Trash`, atomic `wx` `.trashinfo` reservation with `.2`/`.3` deduplication, atomic `rename`, cross-mount `EXDEV` fallback to `$topdir/.Trash/$uid` / `$topdir/.Trash-$uid`, and cleans up placeholder on failure without cross-device copy-delete).
  - **Windows**: pre-rejects paths `>= 260` characters (`WIN32_TRASH_MAX_PATH`), strips `Read-Only` attributes, and invokes system `powershell.exe -NoProfile -NonInteractive` with `Microsoft.VisualBasic.FileIO.FileSystem` passing the path via environment variable.
  - **Hard red line**: if any trash channel fails, the original file/directory remains untouched on disk, the entry is recorded under `failed` with `TRASH_FAILED` (`partialRisk: false`), and CLI exits `1` (it **never** falls back to `fs.rm`).
- **Generalized five-invariant guard & per-component re-check**: rejects malformed leaves (empty, `.`, `..`, case-insensitive `.git` leaves/ancestors including worktree files, `*`, trailing separators, Win32 NTFS trailing dots/spaces and ADS `:`), targets outside declared roots, filesystem roots and home body, symlinked root anchor chains, and duplicate realpaths; a single rejection aborts the whole batch with zero cleanup. Before each deletion or trash move, the owning root chain and every parent component are `lstat`-verified.
- **Output sanitization**: every external path and rule name passes through the single sanitization pipeline (`sanitizeLine` / `sanitizeOutputLine`) before rendering.

For the complete threat model and honest residual-risk ledger, see [Safety Guardrails](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/designs/safety-guardrails.md).

## Standards & Best Practices

`sweep` follows six CLI standards:

- **AI-Agent Friendly & Deterministic Execution**: all 6 built-in presets verify project anchors and reject symlinks, defaulting to dry preview until `--yes` is passed; rules move targets to the OS trash and never downgrade to permanent deletion on failure; supports structured `--json` output and error payloads, predictable exit codes, and the `@iyowei/sweep` programmable API.
- **[clig.dev](https://clig.dev)**: preview-by-default safety (`--yes` required for mutations), strict non-TTY prompt refusal, `stdout` vs. `stderr` separation, and actionable guidance.
- **POSIX & GNU CLI conventions**: `-h` / `--help`, `-V` / `--version`, `kebab-case` flags (`--exclude`, `--include`, `--config`; per-rule age filters are configured via `rules[].olderThanDays`), and clean `0` / `1` / `130` exit codes.
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and non-TTY plain-text fallback without relying on color alone.
- **XDG Base Directory**: stores v2 config under `$XDG_CONFIG_HOME/sweep/config.json` (`~/.config/sweep/config.json` or `%APPDATA%\sweep\config.json`), Linux Trash under `$XDG_DATA_HOME/Trash`, and standalone runtime under `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin CLI shell over [`@iyowei/sweep`](https://github.com/iyowei/clis/blob/main/packages/sweep/README.md), quiet defaults, and explicit precedence (`--config` > `SWEEP_CONFIG` > XDG config path).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [CLI package docs](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/docs/README.md) / [CLI surface design](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/docs/designs/cli-surface.md)
- [Core API package (`@iyowei/sweep`)](https://github.com/iyowei/clis/blob/main/packages/sweep/README.md) / [Product docs & ADRs](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

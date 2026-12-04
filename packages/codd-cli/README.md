# @iyowei/codd-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fcodd-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/codd-cli/README.zh-CN.md)

Template-driven MongoDB 9.0 provisioning CLI (`codd`) for Podman (Linux & macOS) and Kubernetes (Helm): derive WiredTiger cache, connection limits, oplog sizing, zstd/snappy compression, and `ulimit` guards deterministically from server hardware specs, and emit self-contained, 100% collision-free deployment bundles.

This package is a thin CLI shell (argument parser, interactive 4-step terminal wizard, and HIG-style terminal UI) over the programmable API package [`@iyowei/codd`](https://www.npmjs.com/package/@iyowei/codd). For programmatic use in scripts or pipelines, import `@iyowei/codd` directly.

## Requirements

- **Dual runtime**: Bun preferred, Node.js fallback (`>= 22.18.0`, matching `engines.node`).
- Zero third-party runtime dependencies (built-in runtime APIs only; template assets are bundled inside `assets/template/`).
- Runs on macOS, Linux, and Windows (standalone launcher scripts with cwd-hijack protection and artifact SHA-256 self-verification).

## Installation

### 1. Homebrew (macOS / Linux)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime:

```shell
brew install iyowei/tap/codd
```

### 2. One-click script (no Node / Bun prerequisite)

Automatically picks existing `bun` or `node >= 22.18.0`, or installs an isolated private Bun runtime. Supports custom remote URLs via `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `CODD_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# with custom remote URLs
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:CODD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:CODD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:CODD_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun
bunx @iyowei/codd-cli

# with node
npx @iyowei/codd-cli
```

### 4. Global install (npm / bun)

```shell
npm install -g @iyowei/codd-cli
bun install -g @iyowei/codd-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build
chmod +x packages/codd-cli/bin/codd packages/codd-cli/bin/codd.mjs
ln -sf "$PWD/packages/codd-cli/bin/codd" ~/.local/bin/codd
```

Or define a shell alias pointing to the launcher:

```shell
alias codd="/path/to/clis/packages/codd-cli/bin/codd"
```

**Windows** (PowerShell):

```powershell
# Add packages\codd-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\codd-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# launch the interactive 4-step terminal wizard
codd wizard

# export deploy.schema.json, deploy-2c2g.json, and a safe .gitignore into the current directory
codd init

# generate from ./deploy.json or any specified JSON manifest
codd
codd deploy-prod.json
codd -c deploy-prod.json -o ./release-bundles

# validate manifest and preview sizing formulas without writing files
codd deploy-prod.json --dry-run

# rotate app & backup passwords while keeping FINGERPRINT, root, and keyFile unchanged
codd deploy-prod.json --rotate

# stop option parsing with -- for manifest paths starting with '-'
codd -- -staging.json

# self-update or uninstall cleanly (auto-detects Homebrew / standalone / bun / npm / pnpm / yarn / volta)
codd update --check
codd update
codd uninstall --dry-run
codd uninstall
```

## Commands and flags

| Command / Flag                   | Description                                                                                                                                                                      |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `codd wizard` / `-i`, `--wizard` | Launch the interactive 4-step configuration wizard                                                                                                                               |
| `codd init` / `--init-schema`    | Export `deploy.schema.json`, `deploy-2c2g.json`, and safe `.gitignore` into the current directory                                                                                |
| `codd lang [system\|en\|zh]`     | Show or save display language preference (`~/.config/codd/lang.json` / `%APPDATA%\codd\lang.json`; defaults to `system`)                                                         |
| `codd update`                    | Self-update via the active PM or switch source dev symlinks to a global install (`--check`, `--pm`, `--registry`, `--force`, `--verbose`)                                        |
| `codd uninstall`                 | Cleanly uninstall CLI & config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`)                                                                         |
| `codd [manifest.json]`           | Generate deployment bundle(s) from the specified JSON manifest (defaults to `./deploy.json`)                                                                                     |
| `-c`, `--config <path>`          | Explicit path to the JSON manifest file                                                                                                                                          |
| `-o`, `--out <dir>`              | Output directory for generated deployment bundles (defaults to `./dist`)                                                                                                         |
| `--rotate`                       | Rotate app & backup passwords while keeping `FINGERPRINT`, `root`, and `keyFile` unchanged                                                                                       |
| `--rotate-all`                   | Rotate all credentials including `root` and `keyFile` (fresh deployments only)                                                                                                   |
| `--new-fingerprint`              | Generate a brand-new 12-hex instance fingerprint for side-by-side deployment                                                                                                     |
| `--dry-run`                      | Validate manifest and preview computed sizing formulas without writing any files (in wizard mode, also skips saving the manifest file)                                           |
| `--json`                         | Emit structured JSON to `stdout` (`--help`, `--version`, `init`, `lang`, `update`, `uninstall`, `--dry-run`, bundle generation; errors to `stderr`; disables interactive wizard) |
| `--lang <system\|en\|zh>`        | Override CLI display language for the current invocation (also supports `CODD_LANG` / `CLIS_LANG`)                                                                               |
| `--`                             | End of flags; treat the following argument as a literal manifest path                                                                                                            |
| `-V`, `-v`, `--version`          | Print the installed CLI version                                                                                                                                                  |
| `-h`, `--help`                   | Show usage help                                                                                                                                                                  |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `init`, `--dry-run`, `lang`, `update`, and `uninstall`).
- `1`: Argument error, manifest validation error, `update`/`uninstall` failure, corrupted state file, or I/O error.
- `130`: Interactive wizard cancelled by the user (`Ctrl+C` or closed stdin).

## Environment variables

- `CODD_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/codd/lang.json`).
- `CODD_THEME`: Set `light` or `dark` to explicitly select the terminal color theme (falls back to `COLORFGBG`, defaulting to `dark`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI color escape sequences (`stdout` and `stderr` also independently fall back to plain text when redirected to non-TTY streams).
- `CODD_TEMPLATE_DIR`: Optional directory overriding the bundled `assets/template/` root.
- `CODD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `codd update` in precedence order when `--registry` is not passed.

## Generated artifacts

- **`./dist/<prefix>-<name>-<fingerprint>/`**: Self-contained runtime bundle ready to `rsync` to your target Linux/macOS server or apply to Kubernetes (embedded `chart/`).
- **`./.codd-state/`**: Mode `0700` local state directory (auto-protected with an internal `.gitignore`) locking your instance fingerprint, passwords, and ready-to-use MongoDB connection URIs (`*.credentials.txt`).

## Standards & Best Practices

`codd` follows six CLI standards:

- **AI-Agent Friendly & Deterministic Execution**: forbids hand-written `overrides` in `deploy.json`, deriving cache, connection, and oplog settings strictly from hardware formulas; binds a unique instance fingerprint to prevent name collisions; supports non-interactive manifest runs, `--dry-run` validation before writing files, structured `--json` output and error payloads, predictable exit codes, and direct programmatic use via `@iyowei/codd`.
- **[clig.dev](https://clig.dev)**: `stdout` vs. `stderr` separation, interactive wizard with non-TTY safe defaults (`init` / `--dry-run`), `-h` / `--help` everywhere, and actionable validation feedback.
- **POSIX & GNU CLI conventions**: `-h` / `--help`, `-V` / `--version`, `--` end-of-options (e.g. `codd -- -staging.json`), and standard `0` / `1` / `130` exit codes.
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and independent `stdout`/`stderr` `isTTY` checks without relying on color alone.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/codd/lang.json` (`~/.config/codd/lang.json` or `%APPDATA%\codd\lang.json`) and standalone runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin CLI shell over `@iyowei/codd`, clean defaults, and explicit precedence (`--lang` > `CODD_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development

Environment setup, common commands, dual-runtime verification, and commit hooks: see the [development guide](https://github.com/iyowei/clis/blob/main/docs/development.md).

## Documentation

- [CLI surface & contract](https://github.com/iyowei/clis/blob/main/packages/codd-cli/docs/designs/cli-surface.md)
- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [codd product docs hub](https://github.com/iyowei/clis/blob/main/packages/codd/docs/README.md)
- [Programmable API package (`@iyowei/codd`)](https://github.com/iyowei/clis/blob/main/packages/codd/README.md)

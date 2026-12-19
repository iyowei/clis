# @iyowei/rig-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/rig-cli/README.zh-CN.md)

Server engineering & container readiness gate (12-Factor, container, compose, stack).

This CLI is a thin parsing and rendering shell over [`@iyowei/rig`](https://github.com/iyowei/clis/tree/main/packages/rig#readme). For programmatic use in scripts or pipelines, import `@iyowei/rig` directly.

## Requirements

- **Runtime & install paths**: Homebrew, `install.sh`, the repository POSIX wrapper `bin/rig`, and `bunx @iyowei/rig-cli` work with Bun alone or Node.js (`>= 22.18.0`). By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/rig.mjs` (`#!/usr/bin/env node`), requiring `node` (`>= 22.18.0`) on `PATH` to bootstrap before switching to Bun.
- **Host platform**: macOS, Linux, and Windows (standalone launchers with cwd-hijack protection and artifact SHA-256 self-verification).
- **Zero third-party runtime dependencies**.

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm and Homebrew release). Channels 1-4 below work once published; use **5. From source** to run from a repository clone today.

### 1. Homebrew (macOS / Linux, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/rig
```

### 2. One-click script (no Node / Bun prerequisite)

Detects existing `bun` or `node >= 22.18.0` automatically; falls back to an isolated private Bun runtime under `~/.local/share/clis/runtime` and creates a Node-free wrapper at `~/.local/bin/rig`. The package stub [install.sh](https://github.com/iyowei/clis/blob/main/packages/rig-cli/install.sh) delegates to the repository root installer (`--installer-url` overrides the root installer URL); supports `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `RIG_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:RIG_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:RIG_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:RIG_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun hosts without Node)
bunx @iyowei/rig-cli

# with node (requires node >= 22.18.0)
npx @iyowei/rig-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/rig.mjs` (`#!/usr/bin/env node`), which requires `node` (`>= 22.18.0`) on `PATH` (use Homebrew or the one-click script above on pure-Bun hosts without Node).

```shell
npm install -g @iyowei/rig-cli
bun install -g @iyowei/rig-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x packages/rig-cli/bin/rig packages/rig-cli/bin/rig.mjs
ln -sf "$PWD/packages/rig-cli/bin/rig" ~/.local/bin/rig
```

**Windows** (PowerShell):

```powershell
# Add packages\rig-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\rig-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# Audit current repository in strict mode or emit External Verifier JSON v1
rig . --strict
rig . --strict --json

# Include an external infra compose file and filter a single service
rig . --compose ../infra/hosts/woz/compose.yaml --service my-svc --strict

# Targeted single-rule replay, live read-only container check, and baseline diff
rig . --rule container:non-root-user --strict
rig . --runtime --strict --json
rig . --save-baseline && rig . --diff

# Inspect environment, built-in rules, starter config, or switch display language
rig doctor
rig rules
rig init
rig lang en
rig --version
rig --help
```

> **`--json` envelope**: Passing runs write `{ ok: true, report }` to `stdout` (exit `0`); gate failures write `{ ok: false, code: "GATE_FAILED", report }` to `stdout` (exit `1`); usage/runtime errors write `{ ok: false, error: { code, message } }` to `stderr` (exit `1`).

### Live runtime budgets

When `rig . --runtime` runs a temporary read-only container, define optional budgets in `.rig.json` to sample `MemUsage` / `CPUPerc` with `stats --no-stream`:

```json
{
  "runtime": {
    "enabled": true,
    "memoryLimitMb": 32,
    "memoryGrowthLimitMb": 4,
    "cpuLimitPct": 5,
    "statsIntervalMs": 1000
  }
}
```

This enables `12f:runtime-memory-budget`, `12f:runtime-memory-growth`, and `12f:runtime-cpu-budget`. Static container audits also emit `container:oci-healthcheck` when `HEALTHCHECK` appears in a `Containerfile` (OCI format drops it).

## Commands and flags

| Command / Flag              | Description                                                                                            |
| --------------------------- | ------------------------------------------------------------------------------------------------------ |
| `rig [dir]`                 | Audit server repo (`--strict`, `--preset`, `--only`, `--skip`, `--rule`, `--compose`, `--runtime`)     |
| `rig doctor [dir]`          | Inspect Bun/Node runtime, Podman/Docker engines, detected stacks, and discovered configs               |
| `rig rules [--probe <id>]`  | List all built-in readiness rules across `container`, `compose`, `twelve-factor`, and `stack`          |
| `rig init [dir]`            | Generate starter `.rig.json` configuration (`--force` to overwrite)                                    |
| `rig baseline [dir]`        | Display saved local baseline history (`--save-baseline` / `--diff`)                                    |
| `rig lang [system\|en\|zh]` | Show or save display language preference (`~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`)       |
| `rig update`                | Upgrade CLI via detected installer (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`) |
| `rig uninstall`             | Remove CLI and config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`)        |
| `--json`                    | Emit structured JSON to `stdout` and error payloads to `stderr`                                        |
| `--lang <system\|en\|zh>`   | Override display language for this invocation                                                          |
| `--`                        | Stop option parsing for subsequent tokens                                                              |
| `-V, --version`             | Print CLI version                                                                                      |
| `-h, --help`                | Show usage help                                                                                        |

## Exit codes

- `0`: Gate passed or read-only query succeeded (including `--help`, `--version`, `doctor`, `rules`, `lang`, `update`, `uninstall`).
- `1`: Gate failed (`GATE_FAILED`), invalid arguments, or runtime error.
- `130`: Interrupted by `SIGINT` / `SIGTERM`.

## Environment variables

- `RIG_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI colors and fall back to plain text.
- `RIG_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `rig update`.
- `RIG_INSTALLER_URL` / `RIG_BUN_URL`: Custom mirror URLs for one-click install scripts.

## Standards & Best Practices

- **AI-Agent Friendly & Deterministic Execution**: structured `--json` output on `stdout` and uniform `{ ok: false, error: { code, message } }` errors on `stderr`.
- **[clig.dev](https://clig.dev)**: clean `stdout`/`stderr` separation, actionable errors, and `-h`/`--help` everywhere.
- **POSIX & GNU CLI conventions**: `-h`/`--help`, `-V`/`--version`, `--`, and predictable exit codes (`0` / `1`).
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and non-TTY stream checks.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/rig/lang.json` (`~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`) and private runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin shell with explicit precedence (`--lang` > `RIG_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Core API package (`@iyowei/rig`)](https://github.com/iyowei/clis/blob/main/packages/rig/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT

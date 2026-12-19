# @iyowei/taut-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/taut-cli/README.zh-CN.md)

Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts).

This CLI is a thin parsing and rendering shell over [`@iyowei/taut`](https://github.com/iyowei/clis/tree/main/packages/taut#readme). For programmatic use in scripts or pipelines, import `@iyowei/taut` directly.

## Requirements

- **Runtime & install paths**: Homebrew, `install.sh`, the repository POSIX wrapper `bin/taut`, and `bunx @iyowei/taut-cli` work with Bun alone or Node.js (`>= 22.18.0`). By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/taut.mjs` (`#!/usr/bin/env node`), requiring `node` (`>= 22.18.0`) on `PATH` to bootstrap before switching to Bun.
- **Host platform**: macOS, Linux, and Windows (standalone launchers with cwd-hijack protection and artifact SHA-256 self-verification).
- **Zero third-party runtime dependencies**.

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm and Homebrew release). Channels 1-4 below work once published; use **5. From source** to run from a repository clone today.

### 1. Homebrew (macOS / Linux, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/taut
```

### 2. One-click script (no Node / Bun prerequisite)

Detects existing `bun` or `node >= 22.18.0` automatically; falls back to an isolated private Bun runtime under `~/.local/share/clis/runtime` and creates a Node-free wrapper at `~/.local/bin/taut`. The package stub [install.sh](https://github.com/iyowei/clis/blob/main/packages/taut-cli/install.sh) delegates to the repository root installer (`--installer-url` overrides the root installer URL); supports `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `TAUT_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:TAUT_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:TAUT_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:TAUT_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun hosts without Node)
bunx @iyowei/taut-cli

# with node (requires node >= 22.18.0)
npx @iyowei/taut-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/taut.mjs` (`#!/usr/bin/env node`), which requires `node` (`>= 22.18.0`) on `PATH` (use Homebrew or the one-click script above on pure-Bun hosts without Node).

```shell
npm install -g @iyowei/taut-cli
bun install -g @iyowei/taut-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x packages/taut-cli/bin/taut packages/taut-cli/bin/taut.mjs
ln -sf "$PWD/packages/taut-cli/bin/taut" ~/.local/bin/taut
```

**Windows** (PowerShell):

```powershell
# Add packages\taut-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\taut-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# Run the default command or emit machine-readable JSON
taut
taut --json

# Sample runtime memory/CPU steady state for a live PID or a spawned command
taut --runtime-pid 1234 --runtime-max-rss-mb 32 --json
taut --runtime-cmd my-server --runtime-arg server.js --runtime-window-ms 5000 --json

# Switch display language (defaults to system, following OS UI language)
taut lang
taut lang en
taut --lang en

# Print version / help, self-update, or uninstall cleanly
taut --version
taut --help
taut update --check
taut uninstall --dry-run
```

> **`--json` envelope**: Success payloads are written to `stdout` (`{ ok: true, ... }`, exit `0`); failures are written to `stderr` (`{ ok: false, error: { code, message } }`, exit `1`).

## Commands and flags

| Command / Flag                 | Description                                                                                            |
| ------------------------------ | ------------------------------------------------------------------------------------------------------ |
| `taut lang [system\|en\|zh]`   | Show or save display language preference (`~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`)     |
| `taut update`                  | Upgrade CLI via detected installer (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`) |
| `taut uninstall`               | Remove CLI and config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`)        |
| `--only <dims>`                | Run selected dimensions (`dead`, `copy`, `artifact`, `runtime`; default `dead,copy,artifact`)          |
| `--runtime-pid <pid>`          | Sample RSS/growth/CPU/threads steady state of a live PID                                               |
| `--runtime-cmd <cmd>`          | Spawn a command without shell, sample it, then `SIGTERM` it on completion                              |
| `--runtime-arg <arg>`          | Argument for `--runtime-cmd` (repeatable)                                                              |
| `--runtime-window-ms <ms>`     | Sampling window in ms (`1000..30000`, default `5000`)                                                  |
| `--runtime-interval-ms <ms>`   | Sampling interval in ms (`100..5000`, default `500`)                                                   |
| `--runtime-max-rss-mb <mb>`    | Peak RSS budget in MiB                                                                                 |
| `--runtime-max-anon-mb <mb>`   | Peak `RssAnon` budget in MiB (Linux `/proc`)                                                           |
| `--runtime-max-cpu-pct <pct>`  | Average CPU budget in percent (`100` = one full core)                                                  |
| `--runtime-max-growth-mb <mb>` | Max RSS growth in the sampling window in MiB (default `16`)                                            |
| `--strict`                     | Fail on warnings (exit `1`) or missing tools (exit `3`)                                                |
| `--diff <file>`                | Compare against a previous JSON report baseline                                                        |
| `--json`                       | Emit structured JSON to `stdout` and error payloads to `stderr`                                        |
| `--lang <system\|en\|zh>`      | Override display language for this invocation                                                          |
| `--`                           | Stop option parsing for subsequent tokens                                                              |
| `-V, --version`                | Print CLI version                                                                                      |
| `-h, --help`                   | Show usage help                                                                                        |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `lang`, `update`, and `uninstall`).
- `1`: Invalid arguments or runtime error.

## Environment variables

- `TAUT_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI colors and fall back to plain text.
- `TAUT_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `taut update`.
- `TAUT_INSTALLER_URL` / `TAUT_BUN_URL`: Custom mirror URLs for one-click install scripts.

## Standards & Best Practices

- **AI-Agent Friendly & Deterministic Execution**: structured `--json` output on `stdout` and uniform `{ ok: false, error: { code, message } }` errors on `stderr`.
- **[clig.dev](https://clig.dev)**: clean `stdout`/`stderr` separation, actionable errors, and `-h`/`--help` everywhere.
- **POSIX & GNU CLI conventions**: `-h`/`--help`, `-V`/`--version`, `--`, and predictable exit codes (`0` / `1`).
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and non-TTY stream checks.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/taut/lang.json` (`~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`) and private runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin shell with explicit precedence (`--lang` > `TAUT_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Core API package (`@iyowei/taut`)](https://github.com/iyowei/clis/blob/main/packages/taut/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT

# @iyowei/slim-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/slim-cli/README.zh-CN.md)

Lossless-first image compressor (PNG, JPEG, AVIF, WebP).

This CLI is a thin parsing and rendering shell over [`@iyowei/slim`](https://github.com/iyowei/clis/tree/main/packages/slim#readme). For programmatic use in scripts or pipelines, import `@iyowei/slim` directly.

## Requirements

- **Runtime & install paths**: Homebrew, `install.sh`, the repository POSIX wrapper `bin/slim`, and `bunx @iyowei/slim-cli` work with Bun alone or Node.js (`>= 22.18.0`). By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/slim.mjs` (`#!/usr/bin/env node`), requiring `node` (`>= 22.18.0`) on `PATH` to bootstrap before switching to Bun.
- **Host platform**: macOS, Linux, and Windows (standalone launchers with cwd-hijack protection and artifact SHA-256 self-verification).
- **Native codecs**: Bundles prebuilt `sharp` (`libvips`) and `@napi-rs/image` (`oxipng` / `mozjpeg`) binaries (`nativeScopes: ["@img", "@napi-rs"]`, offline-ready via Homebrew).

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm and Homebrew release). Channels 1-4 below work once published; use **5. From source** to run from a repository clone today.

### 1. Homebrew (macOS / Linux, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/slim
```

### 2. One-click script (no Node / Bun prerequisite)

Detects existing `bun` or `node >= 22.18.0` automatically; falls back to an isolated private Bun runtime under `~/.local/share/clis/runtime` and creates a Node-free wrapper at `~/.local/bin/slim`. The package stub [install.sh](https://github.com/iyowei/clis/blob/main/packages/slim-cli/install.sh) delegates to the repository root installer (`--installer-url` overrides the root installer URL); supports `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `SLIM_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/slim-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/slim-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/slim-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/slim-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:SLIM_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:SLIM_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:SLIM_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/slim-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun hosts without Node)
bunx @iyowei/slim-cli

# with node (requires node >= 22.18.0)
npx @iyowei/slim-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/slim.mjs` (`#!/usr/bin/env node`), which requires `node` (`>= 22.18.0`) on `PATH` (use Homebrew or the one-click script above on pure-Bun hosts without Node).

```shell
npm install -g @iyowei/slim-cli
bun install -g @iyowei/slim-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x packages/slim-cli/bin/slim packages/slim-cli/bin/slim.mjs
ln -sf "$PWD/packages/slim-cli/bin/slim" ~/.local/bin/slim
```

**Windows** (PowerShell):

```powershell
# Add packages\slim-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\slim-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# Lossless compression in place (default: 100% bit-exact PNG/JPEG/WebP/AVIF)
slim photo.png
slim ./assets --verify

# Generate 3-tier progressive variants (.avif & .webp) into an output directory
slim ./assets --variants -o ./dist/assets

# Preview lossy compression savings as JSON without modifying files
slim ./photos --lossy --dry-run --json

# Switch display language (defaults to system, following OS UI language)
slim lang
slim lang en
slim --lang en

# Print version / help, self-update, or uninstall cleanly
slim --version
slim --help
slim update --check
slim uninstall --dry-run
```

> **`--json` envelope**: Success payloads are written to `stdout` (`{ ok: true, ... }`, exit `0`); failures are written to `stderr` (`{ ok: false, error: { code, message } }`, exit `1`).

## Commands and flags

| Command / Flag               | Description                                                                                            |
| ---------------------------- | ------------------------------------------------------------------------------------------------------ |
| `slim <path...>`             | Compress image files or directories (PNG / JPEG / WebP / AVIF; lossless by default)                    |
| `slim lang [system\|en\|zh]` | Show or save display language preference (`~/.config/slim/lang.json` / `%APPDATA%\slim\lang.json`)     |
| `slim update`                | Upgrade CLI via detected installer (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`) |
| `slim uninstall`             | Remove CLI and config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`)        |
| `-o, --out <path>`           | Output directory or file (default: atomic in-place overwrite)                                          |
| `--lossy`                    | Enable lossy high-ratio mode (`mozjpeg` JPEG / palette PNG / quality WebP & AVIF)                      |
| `--png-mode <mode>`          | Override PNG mode (`lossless` \| `palette`)                                                            |
| `--jpeg-mode <mode>`         | Override JPEG mode (`lossless` \| `mozjpeg`)                                                           |
| `--variants`                 | Emit `.avif` and `.webp` progressive sidecars next to each output image                                |
| `--variant-mode <mode>`      | Sidecar encoding strategy (`auto` \| `lossless` \| `visual`)                                           |
| `--verify`                   | Assert 100% bit-exact decoded pixels for lossless outputs                                              |
| `--jpeg-quality <n>`         | Lossy JPEG quality `1..100` (default `82`)                                                             |
| `--webp-quality <n>`         | Lossy WebP quality `1..100` (default `80`)                                                             |
| `--avif-quality <n>`         | Lossy AVIF quality `1..100` (default `52`)                                                             |
| `--no-recursive`             | Do not recurse into nested subdirectories                                                              |
| `--concurrency <n>`          | Parallel workers `1..64` (default `min(4, CPUs)`)                                                      |
| `-n, --dry-run`              | Preview savings without writing any files                                                              |
| `--json`                     | Emit structured JSON to `stdout` and error payloads to `stderr`                                        |
| `--lang <system\|en\|zh>`    | Override display language for this invocation                                                          |
| `--`                         | Stop option parsing for subsequent tokens                                                              |
| `-V, --version`              | Print CLI version                                                                                      |
| `-h, --help`                 | Show usage help                                                                                        |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `lang`, `update`, and `uninstall`).
- `1`: Invalid arguments or runtime error.

## Environment variables

- `SLIM_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/slim/lang.json` / `%APPDATA%\slim\lang.json`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI colors and fall back to plain text.
- `SLIM_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `slim update`.
- `SLIM_INSTALLER_URL` / `SLIM_BUN_URL`: Custom mirror URLs for one-click install scripts.

## Standards & Best Practices

- **AI-Agent Friendly & Deterministic Execution**: structured `--json` output on `stdout` and uniform `{ ok: false, error: { code, message } }` errors on `stderr`.
- **[clig.dev](https://clig.dev)**: clean `stdout`/`stderr` separation, actionable errors, and `-h`/`--help` everywhere.
- **POSIX & GNU CLI conventions**: `-h`/`--help`, `-V`/`--version`, `--`, and predictable exit codes (`0` / `1`).
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and non-TTY stream checks.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/slim/lang.json` (`~/.config/slim/lang.json` / `%APPDATA%\slim\lang.json`) and private runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin shell with explicit precedence (`--lang` > `SLIM_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Core API package (`@iyowei/slim`)](https://github.com/iyowei/clis/blob/main/packages/slim/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT

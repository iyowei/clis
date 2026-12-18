# @iyowei/reel-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/reel-cli/README.zh-CN.md)

HD terminal demo video & GIF renderer (VHS, 1080p, centered frame).

This CLI is a thin parsing and rendering shell over [`@iyowei/reel`](https://github.com/iyowei/clis/tree/main/packages/reel#readme). For programmatic use in scripts or pipelines, import `@iyowei/reel` directly.

## Requirements

- **Runtime & install paths**: Homebrew, `install.sh`, the repository POSIX wrapper `bin/reel`, and `bunx @iyowei/reel-cli` work with Bun alone or Node.js (`>= 22.18.0`). By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/reel.mjs` (`#!/usr/bin/env node`), requiring `node` (`>= 22.18.0`) on `PATH` to bootstrap before switching to Bun.
- **Host platform**: macOS, Linux, and Windows (standalone launchers with cwd-hijack protection and artifact SHA-256 self-verification).
- **Zero third-party runtime dependencies**.

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm and Homebrew release). Channels 1-4 below work once published; use **5. From source** to run from a repository clone today.

### 1. Homebrew (macOS / Linux, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/reel
```

### 2. One-click script (no Node / Bun prerequisite)

Detects existing `bun` or `node >= 22.18.0` automatically; falls back to an isolated private Bun runtime under `~/.local/share/clis/runtime` and creates a Node-free wrapper at `~/.local/bin/reel`. The package stub [install.sh](https://github.com/iyowei/clis/blob/main/packages/reel-cli/install.sh) delegates to the repository root installer (`--installer-url` overrides the root installer URL); supports `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `REEL_*` environment variables:

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.ps1 `
  | iex

# with custom remote URLs
$env:REEL_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:REEL_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:REEL_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun hosts without Node)
bunx @iyowei/reel-cli

# with node (requires node >= 22.18.0)
npx @iyowei/reel-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/reel.mjs` (`#!/usr/bin/env node`), which requires `node` (`>= 22.18.0`) on `PATH` (use Homebrew or the one-click script above on pure-Bun hosts without Node).

```shell
npm install -g @iyowei/reel-cli
bun install -g @iyowei/reel-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x packages/reel-cli/bin/reel packages/reel-cli/bin/reel.mjs
ln -sf "$PWD/packages/reel-cli/bin/reel" ~/.local/bin/reel
```

**Windows** (PowerShell):

```powershell
# Add packages\reel-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\reel-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# Check host vhs / ffmpeg / ffprobe readiness
reel doctor

# Render an existing VHS .tape as a crisp 1080p 30fps MP4 with a centered macOS frame
reel packages/fan-cli/docs/assets/demo.tape

# Export MP4 and GIF in a single recording pass (Chinese demo locale)
reel packages/fan-cli/docs/assets/demo.tape -o demo.mp4 -o demo.gif --demo-lang zh

# Record commands directly without writing a .tape file
reel --cmd "fan max" --cmd "fan auto" -o fan.mp4 --fps 30 --resolution 1080p

# Preview generated layout & tape without running vhs/ffmpeg
reel demo.tape --dry-run --json

# Switch display language (defaults to system, following OS UI language)
reel lang
reel lang zh
reel --lang en

# Print version / help, self-update, or uninstall cleanly
reel --version
reel --help
reel update --check
reel uninstall --dry-run
```

> **`--json` envelope**: Success payloads are written to `stdout` (`{ ok: true, ... }`, exit `0`); failures are written to `stderr` (`{ ok: false, error: { code, message } }`, exit `1`).

## Commands and flags

| Command / Flag                    | Description                                                                                            |
| --------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `reel <demo.tape> [options]`      | Render a VHS `.tape` file at true 30/60fps with centered macOS window chrome and BT.709 H.264/VP9/GIF  |
| `reel --cmd "<cmd>" [options]`    | Record repeatable shell commands directly without authoring a `.tape` file                             |
| `reel doctor`                     | Check local `vhs`, `ffmpeg`, and `ffprobe` availability and versions                                   |
| `reel themes`                     | List built-in terminal themes and resolution presets                                                   |
| `-o, --output <path>`             | Output file path (`.mp4` / `.webm` / `.gif`; repeatable to export multiple formats in one pass)        |
| `-r, --resolution <val>`          | Resolution preset (`720p` / `1080p` / `1440p` / `4k`) or `WxH` (default `1080p`)                       |
| `--fps <n>`                       | True constant frame rate (`10..60`, default `30`)                                                      |
| `--chrome <macos\|none>`          | Centered macOS window frame with shadow & hairline border, or frameless canvas (default `macos`)       |
| `--theme <name>` / `--bg <hex>`   | Override terminal theme (default `TokyoNight`) and backdrop hex color (default `#0f111a`)              |
| `--font <family>` / `--font-size` | Override terminal font family and pixel size (auto-scaled by resolution by default)                    |
| `--crf <n>` / `--preset <name>`   | Encoder CRF (`0..35`, default `14`) and x264 preset (default `slow`)                                   |
| `-e, --env <KEY=VAL>`             | Pass custom environment variables to the recording shell (repeatable)                                  |
| `--demo-lang <system\|zh\|en>`    | Set target demo language environment (`CLIS_LANG` / `LANG` / `LC_ALL`, default `system`)               |
| `--dry-run`                       | Preview resolved layout and generated `.tape` without invoking `vhs` or `ffmpeg`                       |
| `reel lang [system\|en\|zh]`      | Show or save display language preference (`~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`)     |
| `reel update`                     | Upgrade CLI via detected installer (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`) |
| `reel uninstall`                  | Remove CLI and config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`)        |
| `--json`                          | Emit structured JSON to `stdout` and error payloads to `stderr`                                        |
| `--lang <system\|en\|zh>`         | Override display language for this invocation                                                          |
| `--`                              | Stop option parsing for subsequent tokens                                                              |
| `-V, --version`                   | Print CLI version                                                                                      |
| `-h, --help`                      | Show usage help                                                                                        |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `lang`, `update`, and `uninstall`).
- `1`: Invalid arguments or runtime error.

## Environment variables

- `REEL_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI colors and fall back to plain text.
- `REEL_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `reel update`.
- `REEL_INSTALLER_URL` / `REEL_BUN_URL`: Custom mirror URLs for one-click install scripts.

## Standards & Best Practices

- **AI-Agent Friendly & Deterministic Execution**: structured `--json` output on `stdout` and uniform `{ ok: false, error: { code, message } }` errors on `stderr`.
- **[clig.dev](https://clig.dev)**: clean `stdout`/`stderr` separation, actionable errors, and `-h`/`--help` everywhere.
- **POSIX & GNU CLI conventions**: `-h`/`--help`, `-V`/`--version`, `--`, and predictable exit codes (`0` / `1`).
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and non-TTY stream checks.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/reel/lang.json` (`~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`) and private runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin shell with explicit precedence (`--lang` > `REEL_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Core API package (`@iyowei/reel`)](https://github.com/iyowei/clis/blob/main/packages/reel/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT

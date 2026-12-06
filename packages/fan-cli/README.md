# @iyowei/fan-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/fan-cli)](https://www.npmjs.com/package/@iyowei/fan-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/fan-cli)](https://www.npmjs.com/package/@iyowei/fan-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Ffan-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/fan-cli/README.zh-CN.md)

Command-line tool (`fan`) to inspect and control Apple Silicon / Mac fan speeds via AppleSMC IOKit with zero third-party runtime dependencies. **No need to install Macs Fan Control or any GUI fan utility**; just run `fan set 3000` or `fan max` to tune system fan speeds directly. By default, `fan set` and `fan min` persist your target as a **minimum speed floor** (holding at least that RPM while automatically ramping higher when CPU/GPU temperatures rise, or pass `--fixed` to lock a constant RPM) and ensure the built-in `LaunchDaemon` is active so fans return to system `auto` (stop spinning) when closing the lid without an external display or entering sleep, then restore on lid open / wake and reboot (pass `--once` for temporary overrides).

This CLI is a thin parsing and rendering shell over [`@iyowei/fan`](https://www.npmjs.com/package/@iyowei/fan). For programmatic use in scripts or automation pipelines, import `@iyowei/fan` directly.

![fan-cli demo](https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/docs/assets/demo.gif)

> **Quick Glossary**:
>
> - **AppleSMC**: Apple's System Management Controller on the logic board that exposes temperature sensors and fan controls on macOS.
> - **LaunchDaemon**: A macOS system background service (`com.iyowei.fan`) that restores your preset on boot and wake, and releases fans to `auto` on sleep.
> - **Active cooling (`auto` & floor) vs. `--fixed`**: By default `fan auto`, `fan set`, and `fan min` share an **intentionally aggressive cooling curve** (linear ramp from `45°C` to full speed at `63°C`; `auto` releases back to `0 RPM` idle at `start - 3°C`). Prefer quieter fans? Tune it anytime via `fan boost <start> [full]` or `fan boost <start..full>` (e.g. `fan boost 55 80`; allowed: start temp `30–85°C`, full-speed temp `35–95°C`, min span `5°C`); add `--fixed` to lock a constant RPM.

## Requirements

- **Runtime & install paths**: Homebrew, `install.sh`, the repository POSIX wrapper `bin/fan`, and `bunx @iyowei/fan-cli` work with Bun alone or Node.js (`>= 22.18.0`) — `bunx` executes `bin/fan.mjs` directly under Bun without kernel shebang resolution. By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/fan.mjs` (`#!/usr/bin/env node`), requiring `node` (`engines.node >= 22.18.0`) on `PATH` for the kernel to bootstrap before switching to Bun; on pure-Bun Macs without Node, use Homebrew (Section 1), `install.sh` (Section 2), `bunx` (Section 3), or symlink `bin/fan` (Section 5).
- **Host platform**: macOS only (`package.json` declares `"os": ["darwin"]`, so package managers reject installation on Linux/Windows with `EBADPLATFORM`, and `packages/fan-cli/install.ps1` rejects Windows zero-network). Targets `arm64` / `x86_64` Macs with AppleSMC (`IOKit`), powered by the bundled native Universal Mach-O helper (`assets/bin/fan-helper`) with **zero Python or Xcode Command Line Tools dependency**; `status`, `boost` (read-only), and `persist status` need no `sudo`, and your first persisted write (`set`, `max`, `min`, `auto`, `boost <range|default>`) or `persist install` elevates once via `/usr/bin/sudo` to start the root `LaunchDaemon` (upgrading from an older Python-based daemon migrates automatically via `fan update` or `fan persist sync`). Once running, `set`, `max`, `min`, `auto`, `boost`, `--once`, and `apply` talk to a restricted local Unix domain socket (`/Library/Application Support/iyowei-fan/fan.sock`, allowlisted validated commands only, mutual UID/root verification) with no repeated `sudo` prompts (falling back to `/usr/bin/sudo` only if the daemon is not installed or its IPC socket is unavailable).
- **Zero third-party runtime dependencies**.

## Installation

### 1. Homebrew (macOS, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/fan
```

### 2. One-click script (macOS, no Node / Bun prerequisite)

Detects existing `bun` or `node >= 22.18.0` automatically; falls back to an isolated private Bun runtime under `~/.local/share/clis/runtime` and creates a Node-free wrapper at `~/.local/bin/fan`. The package stub [install.sh](https://github.com/iyowei/clis/blob/main/packages/fan-cli/install.sh) delegates to the repository root installer (`--installer-url` overrides the root installer URL); supports `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or `FAN_*` environment variables:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh \
    -s -- \
    --installer-url \
      https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.sh \
    --bun-url \
      https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download \
    --registry \
      https://registry.npmmirror.com
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun Macs without Node)
bunx @iyowei/fan-cli

# with node (requires node >= 22.18.0)
npx @iyowei/fan-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/fan.mjs` (`#!/usr/bin/env node`), which requires `node` (`>= 22.18.0`) on `PATH` (use Homebrew or `install.sh` above on pure-Bun hosts without Node). Persisted `fan set` / `max` / `min` / `auto` / `boost` commands automatically install and sync the `LaunchDaemon`; `fan persist install` below is optional for pre-installation or manual repair.

```shell
# Note: global npm / bun install -g symlinks require node on PATH to trigger bin/fan.mjs
npm install -g @iyowei/fan-cli
bun install -g @iyowei/fan-cli

# Optional: pre-install or repair the boot & sleep/wake restore LaunchDaemon
fan persist install
```

### 5. From source (development or bun-only without node)

```shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x packages/fan-cli/bin/fan packages/fan-cli/bin/fan.mjs
ln -sf "$PWD/packages/fan-cli/bin/fan" ~/.local/bin/fan
```

## Usage

```shell
# Show current speed, target RPM, allowed range, and mode for all fans
fan
fan status

# Refresh live status panel in place every 1s (accepts 0.1–3600s e.g. `1` or `1s`, Ctrl+C to exit; pipes fall back to single-line stream, `--json` emits NDJSON)
fan status -w 1

# Emit structured JSON (supported across all subcommands and error outputs)
fan status --json

# Set and persist speed floors (accepts `3000`, `3000rpm`, or `60%`; 0% is min spinning RPM, not off)
fan set 3000
fan set 60%
fan set --fan 0 60%
fan min

# Optional: lock a constant RPM without automatic thermal boost
fan set 3000 --fixed

# Full speed or automatic thermal control (0 RPM idle; aggressive 45°C..63°C boost by default, customizable via `fan boost`)
fan max
fan auto

# Inspect or customize the linear thermal boost curve (default 45°C..63°C cools aggressively; allowed: start temp 30–85°C, full-speed temp 35–95°C, span >=5°C)
fan boost
fan boost 50        # change start temp only (keeps current full-speed temp)
fan boost 55 80     # softer curve for quieter fans
fan boost 55..80    # range syntax
fan boost default   # reset to 45°C..63°C (or: fan boost reset)

# Temporary fixed-speed override without modifying the saved configuration (no thermal boost)
fan set 50% --once
fan max --no-save

# Re-apply saved configuration immediately, or manage the persistence daemon (`fan set --help` / `fan persist --help` for details)
fan apply
fan persist status
fan persist install
fan persist sync
fan persist uninstall

# Full uninstall (removes CLI, LaunchDaemon, saved state, and ~/.config/fan by default; preview or keep selectively)
fan uninstall --dry-run
fan uninstall
fan uninstall --keep-daemon --keep-config  # switch install channel cleanly without sudo

# Switch display language (defaults to `system`, following macOS preferred language)
fan lang
fan lang en
fan lang zh
fan lang system
fan status --lang en

# Print version / help, or self-update (auto-syncs installed LaunchDaemon when needed)
fan --version
fan --help
fan update --check
fan update
```

> **Language**: `fan` automatically detects your macOS system UI language (`system` by default) and supports independent per-tool customization via `fan lang <system|en|zh>` (`~/.config/fan/lang.json`), per-run `--lang <system|en|zh>`, or `FAN_LANG` / `CLIS_LANG`.

> **Tip**: No third-party fan app (such as `Macs Fan Control`) is required. Running `fan set` / `fan max` / `fan min` / `fan auto` / `fan boost <range|default>` persists your preset by default and keeps the `com.iyowei.fan` `LaunchDaemon` installed and synced: `auto`, `set`, and `min` share an **intentionally aggressive default cooling curve** (`45°C..63°C` linear ramp to `maxRpm`; if you prefer quieter fans, customize it anytime via `fan boost <start> [full]` or `start..full`, e.g. `fan boost 55 80` — allowed: start temp `30–85°C`, full-speed temp `35–95°C`, min span `5°C`), cooling back down automatically (`auto` releases back to macOS `0 RPM` idle at `start - 3°C`), releasing fans to `auto` on non-docked lid close, sleep, and headless `DarkWake` (preserving speeds in docked external-display clamshell mode), restoring `state.json` on boot and full wake / lid open, and respecting `--once` temporary overrides. If you previously installed a GUI fan controller and left it running in the background with a fixed preset, quit it first so it does not overwrite `fan` CLI targets.

> **`--json` shapes & `--` separator**:
>
> - **Success (`stdout`, exit `0`)**: `status`, `apply`, and mutation commands (`set`, `max`, `min`, `auto`, `boost <range|default>`) return `FanStatusReport` (`fans`, `hotspotTempC`, `macsFanControlRunning`, `warnings`, `persisted`; mutations `set`/`max`/`min`/`auto`/`boost <range|default>` also include `didPersist` and optional `daemonAction` / `daemonMigratedFromLegacy`); read-only `fan boost --json` returns `{ boostTempC, defaultBoostTempC, isDefault, minTempC, maxTempC, fullTempC, defaultFullTempC, minFullTempC, maxFullTempC, minSpanC, autoReleaseTempC, hotspotTempC?, persisted, fans, warnings }`; `-w --json` streams `{ timestamp, ...FanStatusReport }` JSON lines (NDJSON). `persist` returns `PersistDaemonStatus` (`installed`, `running`, `label`, `plistPath`, `daemonScriptPath`, `statePath`, `socketPath`, `ipcReady`, `logPath`, `state`, plus optional `stateError`; `persist sync --json` also includes `action`). Utility/meta commands (`lang`, `update`, `uninstall`, `-V/--version`, `--help`) return `{ ok: true, ... }` (`update --json` includes `daemonSync` when post-update daemon sync runs).
> - **Failure (`stderr`, exit `1`)**: always emits `{ ok: false, error: { code, message, hint? } }`.
> - **POSIX `--`**: supported to end option parsing before positional tokens (e.g. `fan set -- 3000`); when running locally from source, invoke `./packages/fan-cli/bin/fan` so Bun itself does not strip a root leading `--`.

## Exit codes

- `0`: success (`status`, `set`, `max`, `min`, `auto`, `boost`, `apply`, `persist`, `lang`, `update`, `uninstall`, `--version`, `--help`).
- `1`: failure (invalid arguments, unsupported platform, SMC/daemon failure, or `sudo` permission denied).

## Standards & Best Practices

`fan` follows six CLI standards:

- **AI-Agent Friendly & Deterministic Execution**: structured `--json` output across status, `boost`, `-w --json` NDJSON streams, and error payloads (`{ ok: false, error: { code, message, hint? } }`); configurable linear thermal boost (`45°C..63°C` aggressive default across `auto` and floor presets, tunable via `fan boost`); non-interactive speed control without repeated `sudo` once the root daemon is ready, routed over a local Unix socket (`v=1` strict allowlist) and backed by the `@iyowei/fan` API.
- **[clig.dev](https://clig.dev)**: `stdout` vs. `stderr` separation, subcommand `--help` (`fan set --help`, `fan persist --help`), actionable hints for common mistakes, and `--json` (including NDJSON `--watch` streams and JSON error payloads).
- **POSIX & GNU CLI conventions**: `-h` / `--help`, `-V` / `--version`, `kebab-case` flags (`--no-save`, `--fixed`), and predictable `0` / `1` exit codes.
- **[`NO_COLOR`](https://no-color.org)**: disables ANSI colors on non-empty `NO_COLOR`, and disables in-place redraws / strips all ANSI escapes on `TERM=dumb` or non-TTY streams while keeping plain-text parity.
- **XDG Base Directory**: saves per-tool language preferences under `$XDG_CONFIG_HOME/fan/lang.json` (`~/.config/fan/lang.json`) and standalone runtime under `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin CLI shell over `@iyowei/fan`, quiet defaults, and explicit precedence (`--lang` > `FAN_LANG` > `CLIS_LANG` > `lang.json` > macOS locale).

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [CLI package docs & surface contract](https://github.com/iyowei/clis/blob/main/packages/fan-cli/docs/README.md)
- [Core API package (`@iyowei/fan`)](https://github.com/iyowei/clis/blob/main/packages/fan/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

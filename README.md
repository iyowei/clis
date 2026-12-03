# clis

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](README.zh-CN.md)

A monorepo of command-line tools I build for my own day-to-day work and use as a deterministic execution layer for AI agents. Each tool ships as a symmetric pair: a programmable API package (`@iyowei/<name>`) and a thin CLI package (`@iyowei/<name>-cli`). All packages live under `packages/`, with docs starting from each package's `README.md`.

## Why CLIs

This repo started as a place to keep small utilities for repetitive daily tasks. The more I worked with AI coding agents, the clearer one boundary became: language models are good at reasoning, breaking down problems, and drafting plans, but I do not want a probabilistic model improvising on actions that have to be exact, like deleting files, generating configs, or controlling hardware. Those jobs need a deterministic layer with hard guardrails.

In practice, this feels a lot like putting AI as a natural-language layer on top of Apple's `osascript`. Instead of writing walls of prompts to micromanage every step, or wrapping every tool in a long-running MCP server, I put the deterministic work into solid CLIs and add just a thin slice of Skills on top. That pushes AI cleanly up to the natural-language control layer, and it works remarkably well. It pays off on overhead too: loading a stack of MCP tool schemas into every turn burns context tokens whether the model calls them or not, and gives me extra background servers to babysit. With a CLI, an agent just runs `--help` when it actually needs a tool. Just as important, humans and agents share the exact same interface: I can read what the model ran, replay it verbatim, or drop it straight into a shell script or CI job instead of maintaining a separate black-box protocol for AI.

Safety is the main reason. Telling a model in a prompt to be careful is never enough on its own, so I enforce the hard limits in the tools themselves. Before `sweep` touches disk, its 6 built-in presets verify project anchors, reject symlinks, and default to a dry preview until `--yes` is passed (built-in build-artifact presets delete directly by default and can be switched to `action: "trash"`, while custom `rules` default to the OS trash, and trash mode never falls back to permanent deletion on failure). `codd` forbids hand-written `overrides` in `deploy.json`, derives cache sizes, connection limits, and oplog sizing strictly from hardware formulas, locks an instance fingerprint to prevent name collisions, and supports `--dry-run` checks before writing artifacts. `fan` enforces a `65°C` thermal speed floor that ramps automatically under load, routes post-setup speed changes through a local Unix socket (protocol `v=1` with a strict allowlist) so a running root daemon removes repeated `sudo` prompts, and outputs `--json` for live streams and structured errors.

The other two tools follow the same line. `wake` keeps its `doctor` probe strictly read-only alongside `--json` and non-interactive `--yes` / `--no-wait` flags, while `create-clis` scaffolds repos non-interactively via `--yes`, `--tier`, `--no-git`, and `--no-install`, refuses to overwrite non-empty directories, and runs built-in leftover and formatting checks before finishing. Every CLI in this workspace exposes uniform `--json` output and structured error payloads verified by `lint:cli`. That split is also codified in this repo's `.agents/skills/determinism-audit` (an engineering audit skill that separates deterministic script steps from model reasoning): leave probabilistic reasoning to the AI, and hand deterministic execution to the CLI.

## Packages

- **`create-clis`**: the collection's scaffolding generator, turning this repo's skeleton snapshot into a standalone clis collection repository with capability tiers, generic vocabulary, and a green CI out of the box; usage is documented in its [README](packages/create-clis/README.md).
- **`@iyowei/sweep-cli`**: the `sweep` command-line tool, a general multi-toolchain workspace cleaner covering 6 built-in anchored presets (`node` / `rust` / `python` / `java` / `cpp` / `os-junk`) and custom `rules`, with zero-dependency cross-platform `trash`, v2 configuration (`SWEEP_CONFIG`, default `~/.config/sweep/config.json`), and automatic `init` / `migrate`; installation, usage, configuration, and safety guardrails live in its [README](packages/sweep-cli/README.md) (programmatic API: [`@iyowei/sweep`](packages/sweep/README.md)).
- **`@iyowei/codd-cli`**: the `codd` command-line tool, a template-driven MongoDB 9.0 provisioning generator for Podman (Linux & macOS) and Kubernetes (Helm) with an interactive terminal wizard and collision-free deployment bundles; usage is documented in its [README](packages/codd-cli/README.md) (programmatic API: [`@iyowei/codd`](packages/codd/README.md)).
- **`@iyowei/fan-cli`**: the `fan` command-line tool for reading and manually controlling Apple Silicon / Mac fan speeds via AppleSMC IOKit with persistence across reboots and wakeups and zero third-party runtime dependencies; usage is documented in its [README](packages/fan-cli/README.md) (programmatic API: [`@iyowei/fan`](packages/fan/README.md)).
- **`@iyowei/wake-cli`**: the `wake` command-line tool for subnet-aware Wake-on-LAN magic packets and ordered SSH relay failover with zero third-party runtime dependencies; usage is documented in its [README](packages/wake-cli/README.md) (programmatic API: [`@iyowei/wake`](packages/wake/README.md)).

## Homebrew (macOS / Linux)

Published zero-dependency CLI tools (`fan`, `sweep`, `codd`, `wake`) are also available via the official Homebrew tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)):

```shell
brew install iyowei/tap/fan     # macOS only
brew install iyowei/tap/sweep   # macOS / Linux
brew install iyowei/tap/codd    # macOS / Linux
brew install iyowei/tap/wake    # macOS / Linux
```

## One-Click Install

Each CLI tool supports cross-platform one-click installation (**macOS, Linux, Windows**) without requiring pre-installed Node.js or Bun. The installer checks `PATH` for `bun` or `node >= 22.18.0`; if missing, it automatically downloads an isolated private Bun binary (SHA-256 verified) under `~/.local/share/clis/runtime` (or `%LOCALAPPDATA%\clis\runtime`) without modifying your global environment. Every CLI also ships built-in `<cli> update` and `<cli> uninstall` (clean full removal by default across Homebrew, standalone scripts, and package managers, with `--dry-run` and `--keep-config` / per-tool retention flags).

**macOS / Linux (`curl` or `wget`)**:

Supports custom remote URLs via `--installer-url`, `--bun-url`, `--registry`, `--from-tarball`, or per-tool `CODD_*` / `CREATE_CLIS_*` / `SWEEP_*` / `FAN_*` / `WAKE_*` environment variables:

```shell
# install a tool directly with curl (codd | create-clis | fan | sweep | wake)
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# or with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# or pick a tool via the unified root installer
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/install.sh \
  | sh \
    -s -- \
    --tool codd

# with custom remote URLs (use only a self-hosted or trusted mirror: payloads and checksums share this base URL)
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

Supports per-tool environment variables (`CODD_*` / `CREATE_CLIS_*` / `SWEEP_*` / `FAN_*` / `WAKE_*`) or `-InstallerUrl`, `-BunUrl`, `-Registry`, `-FromTarball`:

```powershell
# install a tool directly
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex

# or pass CLIS_TOOL to the unified root installer
$env:CLIS_TOOL = "codd"
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 `
  | iex

# with custom remote URLs (use only a self-hosted or trusted mirror)
$env:CODD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:CODD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:CODD_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex
```

## CLI Design Standards

Every CLI in this repository is built around six standards:

1. **AI-Agent Friendly & Deterministic Execution**: designed for both humans and agents; mutations accept non-interactive flags (`--yes`, manifest files, or explicit options) and refuse to hang without a TTY; destructive or system-level flows default to previews, read-only probes, or `--dry-run`, with safety guardrails enforced in code rather than prompts; exits with predictable status codes, exposes uniform `--json` output and structured `stderr` error payloads (`{ ok: false, error: { code, message } }`, enforced by `lint:cli`), and pairs with a symmetric `@iyowei/<name>` programmable API.
2. **Command Line Interface Guidelines ([clig.dev](https://clig.dev))**: human-first terminal output, strict `stdout` (data/JSON) vs. `stderr` (errors/spinners) separation, `-h` / `--help` everywhere with real examples, actionable error messages, non-TTY animation degradation, and safe non-interactive rejection instead of hanging on prompts.
3. **POSIX Utility Conventions & GNU Coding Standards**: predictable short flags (`-h` / `-V`) and `kebab-case` long options (`--help` / `--version` / `--dry-run`), `--` end-of-options support where operands may look like flags or subcommands, and consistent exit codes (`0` / `1` / `130`).
4. **`NO_COLOR` ([no-color.org](https://no-color.org))**: honors any non-empty `NO_COLOR` value (along with `TERM=dumb` and independent `stdout`/`stderr` `isTTY` checks) to emit plain text without ANSI escapes, pairing glyphs (`✓` / `!` / `✗`) with text so semantics never rely on color alone.
5. **XDG Base Directory Specification**: stores per-tool configs under `$XDG_CONFIG_HOME` (`~/.config/<tool>/`) and isolated runtimes under `$XDG_DATA_HOME` (`~/.local/share/clis/runtime`) on macOS/Linux (falling back to `%APPDATA%` / `%LOCALAPPDATA%` on Windows), keeping `$HOME` free of stray dotfiles.
6. **12-Factor CLI Apps**: decouples each tool into a pure programmable API (`@iyowei/<name>`) wrapped by a thin CLI shell (`@iyowei/<name>-cli`), keeps default output clean and quiet, and enforces explicit config precedence (`flags > <TOOL>_* env > CLIS_* env > persisted config > defaults`).

## Documentation

- [Engineering documentation index](docs/README.md): repository-level governance, scaffolding design, repo ADRs, and links to every package's docs;
- [Development guide](docs/development.md): environment setup, common commands, dual-runtime verification, release chain, and commit hooks;
- [sweep docs](packages/sweep/docs/README.md): API surface, product designs, safety guardrails, transcription conformance kit, and product ADRs;
- [codd docs](packages/codd/docs/README.md): hardware sizing formulas, Podman & Kubernetes runbooks, visual board (`BOARD.html`), and product ADRs;
- [fan docs](packages/fan/docs/README.md): AppleSMC key contracts, API surface, and CLI surface (`packages/fan-cli/docs/README.md`).
- [wake docs](packages/wake/docs/README.md): Wake-on-LAN API surface, SSH relay architecture ADR, and CLI surface (`packages/wake-cli/docs/README.md`).
- Repo-internal governance skills (`.agents/skills/`): maintainer-only deterministic workflow skills and self-tests (`determinism-audit`, `extract-shared-package`, `harden-loop`, `perf-loop`), excluded from npm packages and `create-clis` scaffolds and verified independently via `bun run ci:skills` (`skills.yml`).

# @iyowei/redd-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/redd-cli)](https://www.npmjs.com/package/@iyowei/redd-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/redd-cli)](https://www.npmjs.com/package/@iyowei/redd-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fredd-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/redd-cli/README.zh-CN.md)

Template-driven Redis 8 provisioning CLI (`redd`) for Podman / Docker (Linux, macOS & Windows) and Kubernetes (Helm): derive COW-aware `maxmemory`, core-reserving `io-threads`, connection and `nofile` limits, 4-layer Linux VM and PVE kernel sysctl tuning, and Redis 8 ACL v2 deterministically from server hardware specs, and emit self-contained, 100% collision-free deployment bundles with zero plaintext secrets stored on your workstation.

This package is a thin CLI shell (argument parser, interactive 4-step terminal wizard, and HIG-style terminal UI) over the programmable API package [`@iyowei/redd`](https://www.npmjs.com/package/@iyowei/redd). For programmatic use in scripts or pipelines, import `@iyowei/redd` directly.

## Design Philosophy: Declarative Source + Domain Compiler

Operating production Redis manually tends to leave behind hand-edited `redis.conf`, deprecated `rename-command` hacks, unaligned sysctl knobs, and divergent backup scripts across hosts. `redd` applies a compiler model to Redis infrastructure:

- **Git-safe declarative source + companion lock**: Keep only your operational intent in a service-first manifest (`redis-<name>.json`, default `shared`) next to its 1:1 non-sensitive companion lock (`redis-<name>.lock.json`). Neither file ever stores passwords, so both commit cleanly to an `infra` Git repository while `dist/` and `.env.secrets` stay ignored. Hand-written `overrides` and `fingerprint` fields are rejected up front.
- **Zero-plaintext workstation & split runtime credentials**: Podman/Docker separates non-sensitive `.env` (safely overwritten on every re-compile) from `0600` `.env.secrets` (server-held; emitted **only** on initial provisioning or `--new-fingerprint`). `users.acl.tmpl`, `redis.conf`, and `sentinel.conf.init` contain zero static passwords; container startup and host-side `make acl-reload` / `.\redd.cmd acl-reload` render `/run/redd/users.acl`, `/run/redd/repl-auth.conf`, and `/run/redd/probe.pass` via stdin. Newly generated passwords appear once in a terminal credential card (or `--json` `ephemeralCredentials`); secondary updates, incremental additions, `--rotate`, and `--rotate-all` keep `dist/` 100% zero-plaintext and never overwrite live credentials.
- **Domain compiler for Redis 8**: `redd` deterministically compiles that manifest into a self-contained deployment bundle targeting Podman / Docker (Linux, macOS, Windows) or Kubernetes (Helm), keeping sizing math, kernel alignment, ACL hardening, and ops scripts inside the compiler:

| You declare                                                                                         | Compiler handles (`redd`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| --------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hardware` (`cpuCores`, `memoryGb`, `diskGb`, `workload`, `expectedAppConnections`) & `persistence` | Derives exact-byte `maxmemory` (75%-80% memory-only; 60%-70% persisted to reserve 30%-40% fork COW headroom), aligned `maxmemory-policy` (`allkeys-lru` vs `noeviction`), core-reserving `io-threads` (`1` below 4C; up to `min(8, floor(cpu)-1)` at `>= 4C`), conditional `lazyfree` / `jemalloc-bg-thread` / `activedefrag`, `maxclients` / `tcp-backlog` / `nofile`, and K8s Guaranteed QoS (`requests == limits`).                                                                                                                                                                                                                                                                                                                                           |
| `nodes[].os` (`linux` / `macos` / `windows`)                                                        | Emits `tune-linux-host.sh` writing fingerprinted Linux VM `sysctl` (`somaxconn >= 2 x tcp-backlog`, `file-max >= 4 x nofile`, `nf_conntrack_max`, `vm.overcommit_memory=1`, `vm.swappiness=1`), `limits.d` `nofile`, THP disable (`never`), and aligned PVE hypervisor reference values; on Windows nodes, emits native `redd.ps1` + `redd.cmd` (PowerShell 5.1/7+, Podman Desktop & Docker Desktop auto-fallback, `icacls` SID ACL hardening, stdin-piped `acl-reload`/`add-app`/`apply-secrets`, daily Task Scheduler jobs).                                                                                                                                                                                                                                   |
| `name`, `stackPrefix`, `backupDir`                                                                  | Locks a 12-hex instance fingerprint in `<stem>.lock.json` (and registers a non-sensitive entry in the global XDG index for `redd ls` & cross-tool `redd`/`codd` host+port / `sentinelPort` conflict alerts) and embeds it across bundle dirs, container/Sentinel names, volumes, networks, backup dirs, `sysctl.d`/`limits.d` files, Helm releases, macOS `.plist`, and Windows scheduled tasks (`ReddRedisBackup-<fp>`).                                                                                                                                                                                                                                                                                                                                        |
| `apps: [{ name, user, keyPrefix?, readOnly? }]`, `port`, `bindIp`                                   | Targets official `redis:8.12.1` (supports `@sha256:` digest pinning, zero custom image builds), renders zero-plaintext `redis.conf`, `sentinel.conf.init`, and `users.acl.tmpl` (`user default off`, least-privilege `admin`, `+ping`-only `probe`, `backup`, `repl`, `sentinel`, and per-app key/channel-scoped roles blocking `-@dangerous -@admin`), injects `0600` `.env.secrets` at runtime into `/run/redd/`, drops privileges to UID `999` (`redis`) via `gosu`/`su-exec` (or non-root `999:999` + `RuntimeDefault` seccomp + `drop ALL` on K8s with `minAvailable: 2` PDBs and optional NetworkPolicy), defaults to `127.0.0.1` and safe port `6479` (wizard recommends non-scanned 5-digit ports), and guards state with ancestor-chain symlink checks. |
| Optional retention & disk limits (`keepDaily`, `keepWeekly`, `backupMinFreeMb`, `backupMaxTotalMb`) | Ships `backup.sh` (`BGSAVE SCHEDULE` + `LASTSAVE` polling, free-space floor & total-size warning, daily/weekly RDB + AOF retention, isolated `--drill` verification), `restore.sh` (RDB magic & tar path-traversal checks + offline RDB-to-AOF `appendonlydir` conversion), and `bench.sh` (ephemeral `__redd_bench__:*` ACL user auto-deleted on exit), with native `.NET GZipStream` parity in `redd.ps1`.                                                                                                                                                                                                                                                                                                                                                     |

- **Upgrades travel with the compiler**: When `redd` ships improved ACL defaults, kernel alignment, or backup/restore safeguards, upgrade the CLI (`redd update`), re-compile from the same manifest, and sync without rewriting fragile deployment scripts across hosts.
- **Clear repo boundary**: Application repositories only consume Redis URIs. Shared cache/data manifests and `*.lock.json` live cleanly in your `infra` repository (co-existing naturally alongside `mongodb-*.json` in the same directory) with global cross-directory discovery via `redd ls`, or pass `--global-only` to keep `cwd` completely untouched.

```text
redis-shared.json + redis-shared.lock.json (Git-safe source)
  -->  redd (domain compiler)
  -->  dist/redis-shared-<fp>/ (disposable bundle; server holds 0600 .env.secrets)
```

## Requirements

- **Runtime & install paths**: Bun preferred, with Node.js (`>= 22.18.0`, matching `engines.node`) as fallback. Homebrew, the one-click scripts (`install.sh` / `install.ps1`), the repository launchers (`bin/redd` on macOS / Linux and `bin/redd.cmd` on Windows), and `bunx @iyowei/redd-cli` run with Bun alone or with Node (`bunx` executes `bin/redd.mjs` directly under Bun without kernel shebang resolution). By contrast, `npx` and global installs (`npm install -g` / `bun install -g`) symlink `bin/redd.mjs` (`#!/usr/bin/env node`), which requires `node` on `PATH` for POSIX kernel bootstrap before switching to Bun. On pure-Bun hosts without Node, choose **1. Homebrew**, **2. One-click script**, **3. Zero install** (`bunx`), or **5. From source** (`bin/redd` / `bin/redd.cmd`) in `Installation`.
- **Host platforms**: macOS, Linux, and Windows (standalone launcher scripts with cwd-hijack protection, isolated `bin/bunfig.toml` for Bun, and `dist/cli.js` SHA-256 self-verification against `dist/manifest.json`).
- **Zero third-party runtime dependencies**: built-in runtime APIs only; template assets are bundled inside `assets/template/`.

## Installation

### 1. Homebrew (macOS / Linux, recommended)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with a Node-free wrapper:

```shell
brew install iyowei/tap/redd
```

### 2. One-click script (no Node / Bun prerequisite)

Detects an existing `bun` or supported Node.js runtime automatically, or installs an isolated private Bun runtime (`~/.local/share/clis/runtime` with a Node-free wrapper at `~/.local/bin/redd` on macOS / Linux; `%LOCALAPPDATA%\clis` on Windows). The package stubs [install.sh](https://github.com/iyowei/clis/blob/main/packages/redd-cli/install.sh) and [install.ps1](https://github.com/iyowei/clis/blob/main/packages/redd-cli/install.ps1) delegate to the repository root installers and support custom mirror overrides via `--installer-url`, `--bun-url`, `--registry`, `--from-tarball` (or PowerShell `-InstallerUrl`, `-BunUrl`, `-Registry`, `-FromTarball`) and the `REDD_INSTALLER_URL`, `REDD_BUN_URL`, and `REDD_REGISTRY` environment variables.

**macOS / Linux**:

```shell
# with curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.sh \
  | sh

# with wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.sh \
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.sh \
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
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.ps1 | iex

# with custom remote URLs
$env:REDD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:REDD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:REDD_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.ps1 `
  | iex
```

### 3. Zero install (quick trial)

```shell
# with bun (works on pure-Bun hosts without Node)
bunx @iyowei/redd-cli

# with node (requires Node >= 22.18.0)
npx @iyowei/redd-cli
```

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (`npm` / `bun install -g`) symlink `bin/redd.mjs` (`#!/usr/bin/env node`), which requires `node` on `PATH` for POSIX kernel bootstrap before switching to Bun. On pure-Bun hosts without Node, use **1. Homebrew** or **2. One-click script** instead.

```shell
# Global npm / bun install -g symlinks require node on PATH to trigger bin/redd.mjs
npm install -g @iyowei/redd-cli
bun install -g @iyowei/redd-cli
```

### 5. From source (development or bun-only without node)

**macOS / Linux**:

```shell
cd "<your clone>/clis"
bun install && bun run build
chmod +x packages/redd-cli/bin/redd packages/redd-cli/bin/redd.mjs
ln -sf "$PWD/packages/redd-cli/bin/redd" ~/.local/bin/redd
```

Or define a shell alias pointing to the launcher:

```shell
alias redd="/path/to/clis/packages/redd-cli/bin/redd"
```

**Windows (PowerShell)**:

```powershell
# Add packages\redd-cli\bin to user PATH (after running `bun install && bun run build`)
$bin = "$env:USERPROFILE\tools\clis\packages\redd-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## Usage

```shell
# launch the interactive 4-step terminal wizard (saves redis-<name>.json + companion lock in cwd)
redd wizard

# list all tracked instances, lock fingerprints, and host/port conflicts across directories
redd list
redd list --local
redd ls --json

# export deploy.schema.json, redis-1c2g.example.json, and a Git-safe .gitignore into cwd
redd init

# export or run strictly inside the global XDG workspace without writing to cwd
redd init --global-only
redd wizard --global-only

# zero-arg smart detection (redis.json > single redis-*.json) or explicit manifest / bare global name
redd
redd redis-shared.json
redd -c redis-shared -o ./release-bundles

# validate manifest and preview sizing formulas without writing files
redd redis-shared.json --dry-run

# emit structured JSON output for scripts and AI agents
redd redis-shared.json --json

# rotate app, backup, and probe ACL passwords while keeping fingerprint, admin, repl, and sentinel unchanged
redd redis-shared.json --rotate

# stop flag parsing with -- for manifest paths starting with '-'
redd -- -staging.json

# show or pin display language (system | en | zh)
redd lang en

# check for updates or preview uninstall actions without making changes
redd update --check
redd uninstall --dry-run
```

## Commands and flags

| Command / Flag                   | Description                                                                                                                                                                                              |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `redd wizard` / `-i`, `--wizard` | Launch the interactive 4-step configuration wizard (saves service-first `redis-<name>.json` with 4-tier conflict naming in `cwd`, or in the global XDG dir with `--global-only`)                         |
| `redd init` / `--init-schema`    | Export `deploy.schema.json`, `redis-1c2g.example.json`, and Git-safe `.gitignore` (`dist/` + `.env.secrets`) into `cwd` (pass `--global-only` to export into the global XDG workspace)                   |
| `redd list` / `redd ls`          | List all globally indexed manifests, companion lock fingerprints, missing-file status, and cross-tool host/port conflicts (supports `--local` for `cwd`-only view and `--json`; read-only, zero secrets) |
| `redd lang [system\|en\|zh]`     | Show or save display language preference (`~/.config/redd/lang.json` / `%APPDATA%\redd\lang.json`; defaults to `system`)                                                                                 |
| `redd update`                    | Upgrade CLI via the detected installer (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`)                                                                                               |
| `redd uninstall`                 | Remove CLI and default config (`--dry-run`, `--keep-config`, `-y`/`--yes`, `--pm`, `--verbose`, `--json`; preserves the global XDG data directory)                                                       |
| `redd [manifest.json]`           | Compile deployment bundle(s) from the specified manifest (zero-arg auto-detects `redis.json` or a single `redis-*.json` in `cwd`; explicit bare names check `cwd` first, then the global XDG index)      |
| `-c`, `--config <path>`          | Explicit path or globally indexed bare name of the JSON manifest file (mutually exclusive with a positional manifest path)                                                                               |
| `-o`, `--out <dir>`              | Output directory for generated bundles (defaults to `<manifestDir>/dist`, or `<globalDataDir>/dist` under `--global-only`; relative `-o` anchors to `cwd`)                                               |
| `--local`                        | Restrict `redd ls` / `redd list` to manifests and companion locks in the current directory only (mutually exclusive with `--global-only`)                                                                |
| `--global-only`                  | Store lock files under global XDG state dir (`~/.local/state/redd/instances/`) and compiled bundles under global XDG data dir (`~/.local/share/redd/dist/` / `REDD_HOME`) with zero writes to `cwd`      |
| `--rotate`                       | Rotate app, `backup`, and `probe` ACL passwords while keeping fingerprint, `admin`, `repl`, and `sentinel` unchanged (outputs newly minted credentials once)                                             |
| `--rotate-all`                   | Rotate all credentials including `admin`, `repl`, and `sentinel` (fresh deployments only; outputs newly minted credentials once)                                                                         |
| `--bootstrap`                    | Re-emit initial credentials and `.env.secrets` / `create-secret.sh` while keeping the current fingerprint (undeployed instances only; mutually exclusive with `--rotate*`)                               |
| `--new-fingerprint`              | Mint a fresh 12-hex instance fingerprint for side-by-side deployments                                                                                                                                    |
| `--dry-run`                      | Validate manifest and preview computed sizing formulas without writing files (never emits `ephemeralCredentials`; in wizard mode, also skips saving the manifest)                                        |
| `--json`                         | Emit structured JSON to `stdout` (`--help`, `--version`, `init`, `list`, `lang`, `update`, `uninstall`, `--dry-run`, bundle generation with optional `ephemeralCredentials`; errors to `stderr`)         |
| `--lang <system\|en\|zh>`        | Override CLI display language for this invocation (also supports `REDD_LANG` / `CLIS_LANG`)                                                                                                              |
| `--`                             | Stop flag parsing; treat the following argument as a literal manifest path                                                                                                                               |
| `-V`, `-v`, `--version`          | Print the current `redd` version                                                                                                                                                                         |
| `-h`, `--help`                   | Show usage help                                                                                                                                                                                          |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `init`, `list`, `--dry-run`, `lang`, `update`, `uninstall`, and bundle generation).
- `1`: Error (invalid flags, manifest validation failure, ambiguous zero-arg candidates `AMBIGUOUS_MANIFEST`, `wizard --json` rejection, corrupted lock file, `update`/`uninstall` failure, missing templates, or I/O error).
- `130`: Cancelled (interactive wizard interrupted via `Ctrl+C` or closed stdin / EOF).

During interactive raw-mode sessions, `SIGTERM` and `SIGHUP` restore terminal state and re-raise the signal (falling back to exit codes `143` and `129` if re-raising fails). When the launcher spawns a cross-runtime child process, signal terminations are re-raised to preserve native signal exit status (falling back to `1` if re-raising fails).

## Environment variables

- `REDD_STATE_HOME` / `REDD_HOME`: Override the global XDG state dir storing `index.json` and `--global-only` locks (precedence: `REDD_STATE_HOME` > `REDD_HOME/state` > `$XDG_STATE_HOME/redd` or `~/.local/state/redd` on POSIX, `%LOCALAPPDATA%\redd\state` on Windows) and global XDG data dir storing `--global-only` `dist/` bundles & `init --global-only` templates (`REDD_HOME` > `$XDG_DATA_HOME/redd` or `~/.local/share/redd`, Windows `%LOCALAPPDATA%\redd`). Kept separate from `~/.config/redd` so `redd uninstall` never deletes your index or bundles.
- `REDD_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/redd/lang.json`).
- `REDD_THEME` / `COLORFGBG`: Set `REDD_THEME` to `light` or `dark` to select the terminal color theme explicitly (falls back to `COLORFGBG`, defaulting to `dark`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI color escape sequences (`stdout` and `stderr` also independently fall back to plain text when redirected to non-TTY streams). Setting `TERM=dumb` also disables raw-mode cursor widgets and falls back to non-interactive line-by-line wizard prompts.
- `REDD_TEMPLATE_DIR`: Optional directory overriding the bundled `assets/template/` root.
- `REDD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `redd update` in precedence order when `--registry` is not passed.

## Generated artifacts & credential lifecycle

- **`<manifestDir>/<stem>.lock.json` (Git-safe companion lock, `0644`)**: 1:1 non-sensitive lock anchored next to each manifest (`redis-shared.json` -> `redis-shared.lock.json`), locking the 12-hex `fingerprint`, target host/port summaries, system ACL usernames, and `provisionedApps` entries. Zero passwords are ever persisted locally.
- **`~/.local/state/redd/index.json` (Global non-sensitive XDG state index)**: Automatically updated on every compile so `redd ls` tracks all instances across directories, resolves bare names from any `cwd`, and warns on duplicate host/port or `sentinelPort` allocations (including cross-tool checks against `codd`). Pass `--global-only` to store locks under `<stateDir>/instances/<fp>.lock.json` and `dist/` under `<globalDataDir>/dist/` with zero writes to `cwd`.
- **`<manifestDir>/dist/` (Disposable compiled bundles)**:
  - **Podman / Docker `single`**: `<manifestDir>/dist/<prefix>-<name>-<fingerprint>/` with non-sensitive `.env`, zero-plaintext `redis.conf` & `users.acl.tmpl`, `podman-compose.yml`, and `.env.secrets` (`0600`, emitted **only** on initial provisioning, `--bootstrap`, or `--new-fingerprint`; held by the server afterwards — secondary updates, incremental additions, and `--rotate`/`--rotate-all` never emit `.env.secrets`). Linux/macOS nodes emit `Makefile` (`check-env`, `add-app`, `apply-secrets`, `acl-reload`, `tune-host`, `up`), `tune-linux-host.sh`, `backup.sh`, `restore.sh`, `bench.sh`, plus `com.redd.redis-backup-<fingerprint>.plist` on macOS; Windows nodes emit native `redd.ps1` and `redd.cmd` (`.\redd.cmd up && .\redd.cmd status`, `acl-reload`, `add-app`, `apply-secrets`).
  - **Podman `sentinel`**: three node bundles `<manifestDir>/dist/<prefix>-<name>-<fingerprint>-<node>/`, each with zero-plaintext `redis.conf`, `users.acl.tmpl`, and `sentinel.conf.init`, plus `.env.secrets` (`0600`, initial provisioning / `--new-fingerprint` only).
  - **Kubernetes (`k8s-single` / `k8s-sentinel`)**: `<manifestDir>/dist/<release>-k8s/` (or `<manifestDir>/dist/<release>-<fingerprint>-k8s/`) with portable `chart/`, zero-plaintext `values.generated.yaml`, `deploy.sh` (`0700`, safe against overwriting existing Secrets), `create-secret.sh` (`0700`, emitted **only** on initial deploy without `existingSecret`), and zero-plaintext `patch-secret-apps.sh` (`0700`) for incremental app additions.
- **One-time credentials**: Newly minted passwords appear once in the terminal credential card (or `--json` `ephemeralCredentials`) during initial provisioning, incremental app addition, `--rotate`, or `--rotate-all`. Secondary non-sensitive updates and `--dry-run` never emit secrets.
- **Windows NTFS advisory**: POSIX `0600` modes are not enforced by NTFS on Windows when `.env.secrets` or `create-secret.sh` is emitted; `redd` emits a warning to restrict ACLs via `icacls`.

## Standards & Best Practices

`redd` follows six CLI standards:

- **AI-Agent Friendly & Deterministic Execution**: forbids hand-written `overrides` and `fingerprint` fields in manifests, deriving `maxmemory`, `io-threads`, connection limits, and kernel tuning strictly from hardware and persistence formulas; keeps local locks zero-plaintext and Git-safe; supports non-interactive manifest runs, `--dry-run` validation before writing files, structured `--json` output and error payloads (including `AMBIGUOUS_MANIFEST`), predictable exit codes, and direct programmatic use via `@iyowei/redd`.
- **[clig.dev](https://clig.dev)**: `stdout` vs. `stderr` separation, interactive 4-step wizard with non-TTY safe paths (`init` / `--dry-run` / line-mode fallback), `-h` / `--help` everywhere, and actionable validation feedback.
- **POSIX & GNU CLI conventions**: `-h` / `--help`, `-V` / `-v` / `--version`, `--` end-of-options (e.g. `redd -- -staging.json`), and standard `0` / `1` / `130` exit codes.
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and independent `stdout`/`stderr` `isTTY` checks without relying on color alone.
- **XDG Base Directory**: stores display language settings in `$XDG_CONFIG_HOME/redd/lang.json` (`~/.config/redd/lang.json` or `%APPDATA%\redd\lang.json`), maintains the global non-sensitive index & `--global-only` locks in `$XDG_STATE_HOME/redd` (`~/.local/state/redd` or `%LOCALAPPDATA%\redd\state`), and stores `--global-only` bundles in `$XDG_DATA_HOME/redd` (`~/.local/share/redd` or `%LOCALAPPDATA%\redd`).
- **12-Factor CLI**: thin CLI shell over `@iyowei/redd`, clean defaults, and explicit precedence (`--lang` > `REDD_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development

Environment setup, common commands, dual-runtime verification, and commit hooks: see the [development guide](https://github.com/iyowei/clis/blob/main/docs/development.md).

## Documentation

- [CLI surface & contract](https://github.com/iyowei/clis/blob/main/packages/redd-cli/docs/designs/cli-surface.md)
- [Non-sensitive state & split credentials ADR (0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [redd product docs hub](https://github.com/iyowei/clis/blob/main/packages/redd/docs/README.md)
- [Programmable API package (`@iyowei/redd`)](https://github.com/iyowei/clis/blob/main/packages/redd/README.md)

## License

MIT

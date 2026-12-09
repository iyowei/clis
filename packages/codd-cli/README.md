# @iyowei/codd-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fcodd-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/codd-cli/README.zh-CN.md)

Template-driven MongoDB 9.0 provisioning CLI (`codd`) for Podman (Linux & macOS) and Kubernetes (Helm): derive WiredTiger cache, connection limits, oplog sizing, zstd/snappy compression, and `ulimit` guards deterministically from server hardware specs, and emit self-contained, 100% collision-free deployment bundles with zero plaintext secrets stored on your workstation.

This package is a thin CLI shell (argument parser, interactive 4-step terminal wizard, and HIG-style terminal UI) over the programmable API package [`@iyowei/codd`](https://www.npmjs.com/package/@iyowei/codd). For programmatic use in scripts or pipelines, import `@iyowei/codd` directly.

## Design Philosophy: Declarative Source + Domain Compiler

Maintaining production MongoDB by hand usually means copy-pasting `podman-compose.yml`, `mongod.conf`, backup scripts, and kernel sysctl snippets across servers until they silently drift. `codd` treats infrastructure the way a compiler treats source code:

- **Git-safe declarative source + companion lock**: Keep only your intent in a service-first manifest (`mongodb-<name>.json`, default `shared`) next to its 1:1 non-sensitive companion lock (`mongodb-<name>.lock.json`). Neither file ever stores passwords or `keyFile`, so both commit cleanly to an `infra` Git repository while `dist/` and `.env.secrets` stay ignored. Hand-written `overrides` and `fingerprint` fields are rejected up front.
- **Zero-plaintext workstation & split runtime credentials**: Podman separates non-sensitive `.env` (safely overwritten on every re-compile) from `0600` `.env.secrets` (server-held; emitted **only** on initial provisioning or `--new-fingerprint`). Newly generated passwords appear once in a terminal credential card (or `--json` `ephemeralCredentials`); secondary updates, incremental additions, `--rotate`, and `--rotate-all` keep `dist/` 100% zero-plaintext and never overwrite live credentials. Use `make add-extra-app` or `make apply-secrets` via stdin on the server for safe incremental or rotation updates.
- **Domain compiler for MongoDB 9.0**: `codd` deterministically compiles your manifest into a self-contained runtime bundle for Podman (`single` / `replica-set`) or Kubernetes (`k8s-single` / `k8s-rs`), encapsulating sizing math, host tuning, and operational safeguards inside the compiler:

| You declare                                                                                         | Compiler handles (`codd`)                                                                                                                                                                                                                                                                                                                                               |
| --------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hardware` (`cpuCores`, `memoryGb`, `diskGb`, `workload`, `expectedAppConnections`)                 | Derives WiredTiger cache (`0.45-0.55 x (RAM - 1)`), non-cache connection ceiling, `oplogSizeMB`, block compression (`zstd` vs `snappy`), `nofile` ulimit (`>= 65536`, omitting `nproc` for rootless Podman), `stop_grace_period`, and K8s `requests.memory == limits.memory`.                                                                                           |
| `nodes[].os` (`linux` / `macos`)                                                                    | Emits `tune-linux-host.sh` (`make tune-host` / `make check-perf`) for MongoDB 9.0 per-CPU TCMalloc THP (`always` / `defer+madvise` / `max_ptes_none=0`), `vm.swappiness=1`, `vm.overcommit_memory=1`, `vm.max_map_count >= 262144`, `GLIBC_TUNABLES=glibc.pthread.rseq=0`, macOS Podman VM RAM checks, lightweight TCP healthchecks, and `startupWarnings` inspection.  |
| `name`, `stackPrefix`, `backupDir`                                                                  | Locks a 12-hex instance fingerprint in `<stem>.lock.json` (and registers a non-sensitive entry in the global XDG index for `codd ls` & cross-tool `codd`/`redd` port conflict alerts), embedding it across bundle dirs, stack dirs, containers, volumes, networks, backup paths, Helm releases, and macOS `.plist` jobs so co-located instances never collide.          |
| `apps: [{ db, user }]`, `port`, `bindIp`                                                            | Enforces auth + keyFile (single-node replica set for multi-document transactions), per-DB `readWrite` app accounts, a `backup`-role-only user, `127.0.0.1` loopback default, safe port `27117` (wizard recommends non-scanned 5-digit ports), strict whitelist path/injection checks, split `.env`/`.env.secrets` (`0600`), and symlink/hard-link-guarded state writes. |
| Optional retention & disk limits (`keepDaily`, `keepWeekly`, `backupMinFreeMb`, `backupMaxTotalMb`) | Ships a containerized `mongo-tools` image (`mongodump --gzip` with `secondaryPreferred`), 4-layer disk-exhaustion guards (stale `.partial` cleanup, free-space gate, daily/weekly hardlink retention, total-size pruning keeping at least 1 copy per DB), and `make drill` running an isolated Unix-socket sandbox `mongod` restore check without touching production.  |

- **Upgrades travel with the compiler**: When `codd` ships better kernel checks, compression rules, or backup/drill scripts, run `codd update`, re-compile from the same manifest, and sync the updated bundle instead of hand-editing shell scripts on every host.
- **Clear repo boundary**: Application repositories only consume connection URIs. Shared database manifests and `*.lock.json` live cleanly in your `infra` repository (co-existing naturally alongside `redis-*.json` in the same directory) with global cross-directory discovery via `codd ls`, or pass `--global-only` to keep `cwd` completely untouched.

```text
mongodb-shared.json + mongodb-shared.lock.json (Git-safe source)
  -->  codd (domain compiler)
  -->  dist/mongo-shared-<fp>/ (disposable bundle; server holds 0600 .env.secrets)
```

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
# launch the interactive 4-step terminal wizard (saves mongodb-<name>.json + companion lock in cwd)
codd wizard

# list all tracked instances, lock fingerprints, and host/port conflicts across directories
codd list
codd list --local
codd ls --json

# export deploy.schema.json, mongodb-2c2g.example.json, and a Git-safe .gitignore into cwd
codd init

# export or run strictly inside the global XDG workspace without writing to cwd
codd init --global-only
codd wizard --global-only

# zero-arg smart detection (mongodb.json > single mongodb-*.json) or explicit manifest / bare global name
codd
codd mongodb-shared.json
codd -c mongodb-shared -o ./release-bundles

# validate manifest and preview sizing formulas without writing files
codd mongodb-shared.json --dry-run

# rotate app & backup passwords while keeping FINGERPRINT, root, and keyFile unchanged
codd mongodb-shared.json --rotate

# stop option parsing with -- for manifest paths starting with '-'
codd -- -staging.json

# migrate any MongoDB instance safely (interactive wizard, SSH tunnel, rename, or offline archive)
codd migrate -i
codd migrate --from mongodb://127.0.0.1:27017/huso --from-ssh ops@old-host --to mongodb-shared.json --to-db links --dry-run
CODD_FROM_PASSWORD='...' codd migrate --from mongodb://reader@127.0.0.1:27017/huso --from-ssh ops@old-host --to mongodb-shared.json --to-db links --post-backup
codd migrate --from-archive ./huso.archive.gz --from-db huso --to mongodb-shared.json --to-db links

# self-update or uninstall cleanly (auto-detects Homebrew / standalone / bun / npm / pnpm / yarn / volta)
codd update --check
codd update
codd uninstall --dry-run
codd uninstall
```

## Commands and flags

| Command / Flag                   | Description                                                                                                                                                                                                                                                                                                                                                                                      |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `codd wizard` / `-i`, `--wizard` | Launch the interactive 4-step configuration wizard (saves service-first `mongodb-<name>.json` with 4-tier conflict naming in `cwd`, or in the global XDG dir with `--global-only`)                                                                                                                                                                                                               |
| `codd migrate [options]`         | Safely migrate MongoDB from a live URI (with optional `--from-ssh`/`--to-ssh` tunnels) or `--from-archive` into a target URI or `codd` manifest (`--from-db`/`--to-db`/`--map`, `--include`/`--exclude`, `-i/--wizard`, `--dry-run`, `--stream`, `--oplog`, `--drop`, `--strip-deprecated-index-options`, `--no-index-restore`, `--keep-archive`, `--post-backup`, `--tools`, `--yes`, `--json`) |
| `codd init` / `--init-schema`    | Export `deploy.schema.json`, `mongodb-2c2g.example.json`, and Git-safe `.gitignore` (`dist/` + `.env.secrets`) into `cwd` (pass `--global-only` to export into the global XDG workspace)                                                                                                                                                                                                         |
| `codd list` / `codd ls`          | List all globally indexed manifests, companion lock fingerprints, missing-file status, and cross-tool host/port conflicts (supports `--local` for `cwd`-only view and `--json`; read-only, zero secrets)                                                                                                                                                                                         |
| `codd lang [system\|en\|zh]`     | Show or save display language preference (`~/.config/codd/lang.json` / `%APPDATA%\codd\lang.json`; defaults to `system`)                                                                                                                                                                                                                                                                         |
| `codd update`                    | Self-update via the active PM or switch source dev symlinks to a global install (`--check`, `--pm`, `--registry`, `--force`, `--verbose`, `--json`)                                                                                                                                                                                                                                              |
| `codd uninstall`                 | Cleanly uninstall CLI & config (`--dry-run`, `--keep-config`, `-y/--yes`, `--pm`, `--verbose`, `--json`; preserves the global XDG data directory)                                                                                                                                                                                                                                                |
| `codd [manifest.json]`           | Compile deployment bundle(s) from the specified manifest (zero-arg auto-detects `mongodb.json` or a single `mongodb-*.json` in `cwd`; explicit bare names check `cwd` first, then fall back to the global XDG index)                                                                                                                                                                             |
| `-c`, `--config <path>`          | Explicit path or globally indexed bare name of the JSON manifest file                                                                                                                                                                                                                                                                                                                            |
| `-o`, `--out <dir>`              | Output directory for generated bundles (defaults to `<manifestDir>/dist`, or `<globalDataDir>/dist` under `--global-only`; relative `-o` anchors to `cwd`)                                                                                                                                                                                                                                       |
| `--local`                        | Restrict `codd ls` / `codd list` to manifests and companion locks in the current directory only (mutually exclusive with `--global-only`)                                                                                                                                                                                                                                                        |
| `--global-only`                  | Store lock files under global XDG state dir (`~/.local/state/codd/instances/`) and compiled bundles under global XDG data dir (`~/.local/share/codd/dist/` / `CODD_HOME`) with zero writes to `cwd`                                                                                                                                                                                              |
| `--rotate`                       | Rotate app & backup passwords while keeping `FINGERPRINT`, `root`, and `keyFile` unchanged (outputs newly minted credentials once)                                                                                                                                                                                                                                                               |
| `--rotate-all`                   | Rotate all credentials including `root` and `keyFile` (fresh deployments only; outputs newly minted credentials once)                                                                                                                                                                                                                                                                            |
| `--bootstrap`                    | Re-emit initial credentials and `.env.secrets` / `create-secret.sh` while keeping the current fingerprint (undeployed instances only; mutually exclusive with `--rotate*`)                                                                                                                                                                                                                       |
| `--new-fingerprint`              | Generate a brand-new 12-hex instance fingerprint for side-by-side deployment                                                                                                                                                                                                                                                                                                                     |
| `--dry-run`                      | Validate manifest and preview computed sizing formulas without writing any files (never emits `ephemeralCredentials`; in wizard mode, also skips saving the manifest)                                                                                                                                                                                                                            |
| `--json`                         | Emit structured JSON to `stdout` (`--help`, `--version`, `init`, `list`, `lang`, `update`, `uninstall`, `--dry-run`, bundle generation with optional `ephemeralCredentials`; errors to `stderr`; disables interactive wizard)                                                                                                                                                                    |
| `--lang <system\|en\|zh>`        | Override CLI display language for the current invocation (also supports `CODD_LANG` / `CLIS_LANG`)                                                                                                                                                                                                                                                                                               |
| `--`                             | End of flags; treat the following argument as a literal manifest path                                                                                                                                                                                                                                                                                                                            |
| `-V`, `-v`, `--version`          | Print the installed CLI version                                                                                                                                                                                                                                                                                                                                                                  |
| `-h`, `--help`                   | Show usage help                                                                                                                                                                                                                                                                                                                                                                                  |

## Exit codes

- `0`: Completed successfully (including `--help`, `--version`, `init`, `list`, `--dry-run`, `lang`, `update`, and `uninstall`).
- `1`: Argument error, manifest validation error, ambiguous zero-arg candidates (`AMBIGUOUS_MANIFEST`), `update`/`uninstall` failure, corrupted lock file, or I/O error.
- `130`: Interactive wizard cancelled by the user (`Ctrl+C` or closed stdin).

## Environment variables

- `CODD_STATE_HOME` / `CODD_HOME`: Override the global XDG state dir storing `index.json` and `--global-only` locks (precedence: `CODD_STATE_HOME` > `CODD_HOME/state` > `$XDG_STATE_HOME/codd` or `~/.local/state/codd` on POSIX, `%LOCALAPPDATA%\codd\state` on Windows) and global XDG data dir storing `--global-only` `dist/` bundles & `init --global-only` templates (`CODD_HOME` > `$XDG_DATA_HOME/codd` or `~/.local/share/codd`, Windows `%LOCALAPPDATA%\codd`). Kept separate from `~/.config/codd` so `codd uninstall` never deletes your index or bundles.
- `CODD_FROM_PASSWORD` / `CODD_TO_PASSWORD` / `CODD_TO_APP_PASSWORD`: Passwords for `codd migrate` source, target root, and optional Stage 4 target app reconciliation (CLI password flags and inline URI passwords are rejected to prevent process-list and shell-history leaks).
- `CODD_LANG` / `CLIS_LANG`: Override display language (`system` / `en` / `zh`, lower precedence than `--lang`, higher than `~/.config/codd/lang.json`).
- `CODD_THEME`: Set `light` or `dark` to explicitly select the terminal color theme (falls back to `COLORFGBG`, defaulting to `dark`).
- `NO_COLOR` / `TERM=dumb`: Disable ANSI color escape sequences (`stdout` and `stderr` also independently fall back to plain text when redirected to non-TTY streams).
- `CODD_TEMPLATE_DIR`: Optional directory overriding the bundled `assets/template/` root.
- `CODD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: Custom npm registry URL used by `codd update` in precedence order when `--registry` is not passed.

## Generated artifacts & credential lifecycle

- **`<manifestDir>/<stem>.lock.json` (Git-safe companion lock, `0644`)**: 1:1 non-sensitive lock anchored next to each manifest (`mongodb-shared.json` -> `mongodb-shared.lock.json`), locking the 12-hex `fingerprint`, target host/port summaries, system usernames, `primaryAppDb`, and `provisionedApps` entries. Zero passwords or `keyFile` are ever persisted locally.
- **`~/.local/state/codd/index.json` (Global non-sensitive XDG state index)**: Automatically updated on every compile so `codd ls` tracks all instances across directories, resolves bare names from any `cwd`, and warns on duplicate host/port allocations (including cross-tool checks against `redd`). Pass `--global-only` to store locks under `<stateDir>/instances/<fp>.lock.json` and `dist/` under `<globalDataDir>/dist/` with zero writes to `cwd`.
- **`<manifestDir>/dist/<prefix>-<name>-<fingerprint>/` (Disposable compiled bundle)**:
  - **Podman**: `.env` (pure non-sensitive config, safely overwritten on re-compile), `.env.secrets` (`0600`, emitted **only** on initial provisioning, `--bootstrap`, or `--new-fingerprint`; held by the server afterwards — secondary updates, incremental additions, and `--rotate`/`--rotate-all` never emit `.env.secrets`), `podman-compose.yml`, `mongod.conf`, `Makefile` (`check-env`, `add-extra-app`, `apply-secrets`, `tune-host`, `up`, `backup`, `drill`), and containerized `mongo-tools`.
  - **Kubernetes (Helm)**: Portable `chart/`, zero-plaintext `values.generated.yaml`, `deploy.sh` (`0700`, safe against overwriting existing Secrets), `create-secret.sh` (`0700`, emitted **only** on initial deploy without `existingSecret`), and zero-plaintext `patch-secret-apps.sh` (`0700`) when adding new apps incrementally.
- **One-time credentials**: Newly minted passwords appear once in the terminal credential card (or `--json` `ephemeralCredentials`) during initial provisioning, incremental app addition, `--rotate`, or `--rotate-all`. Secondary non-sensitive updates and `--dry-run` never emit secrets.

## Standards & Best Practices

`codd` follows six CLI standards:

- **AI-Agent Friendly & Deterministic Execution**: forbids hand-written `overrides` and `fingerprint` in manifests, deriving cache, connection, and oplog settings strictly from hardware formulas; keeps local locks zero-plaintext and Git-safe; supports non-interactive manifest runs, `--dry-run` validation before writing files, structured `--json` output and error payloads (including `AMBIGUOUS_MANIFEST`), predictable exit codes, and direct programmatic use via `@iyowei/codd`.
- **[clig.dev](https://clig.dev)**: `stdout` vs. `stderr` separation, interactive wizard with non-TTY safe defaults (`init` / `--dry-run`), `-h` / `--help` everywhere, and actionable validation feedback.
- **POSIX & GNU CLI conventions**: `-h` / `--help`, `-V` / `--version`, `--` end-of-options (e.g. `codd -- -staging.json`), and standard `0` / `1` / `130` exit codes.
- **[`NO_COLOR`](https://no-color.org)**: honors non-empty `NO_COLOR`, `TERM=dumb`, and independent `stdout`/`stderr` `isTTY` checks without relying on color alone.
- **XDG Base Directory**: stores language settings in `$XDG_CONFIG_HOME/codd/lang.json` (`~/.config/codd/lang.json` or `%APPDATA%\codd\lang.json`), maintains the global non-sensitive index & `--global-only` locks in `$XDG_STATE_HOME/codd` (`~/.local/state/codd` or `%LOCALAPPDATA%\codd\state`), stores `--global-only` bundles in `$XDG_DATA_HOME/codd` (`~/.local/share/codd` or `%LOCALAPPDATA%\codd`), and isolates standalone runtime in `~/.local/share/clis/runtime`.
- **12-Factor CLI**: thin CLI shell over `@iyowei/codd`, clean defaults, and explicit precedence (`--lang` > `CODD_LANG` > `CLIS_LANG` > `lang.json` > OS locale).

## Development

Environment setup, common commands, dual-runtime verification, and commit hooks: see the [development guide](https://github.com/iyowei/clis/blob/main/docs/development.md).

## Documentation

- [CLI surface & contract](https://github.com/iyowei/clis/blob/main/packages/codd-cli/docs/designs/cli-surface.md)
- [Database migration design (`codd migrate`)](https://github.com/iyowei/clis/blob/main/packages/codd/docs/designs/migration.md)
- [Non-sensitive state & split credentials ADR (0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [codd product docs hub](https://github.com/iyowei/clis/blob/main/packages/codd/docs/README.md)
- [Programmable API package (`@iyowei/codd`)](https://github.com/iyowei/clis/blob/main/packages/codd/README.md)

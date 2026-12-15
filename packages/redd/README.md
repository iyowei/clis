# @iyowei/redd

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/redd)](https://www.npmjs.com/package/@iyowei/redd)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/redd)](https://www.npmjs.com/package/@iyowei/redd)
![node](https://img.shields.io/node/v/%40iyowei%2Fredd)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/redd/README.zh-CN.md)

Programmable API and template assets for template-driven Redis 8 provisioning on Podman / Docker (Linux / macOS / Windows) and Kubernetes (Helm): deterministic hardware and 4-layer kernel sizing, Redis 8 ACL v2, zero-plaintext local companion locks, split runtime credentials, and 100% collision-free fingerprint isolation.

This package is a **pure programmable library** (no `bin` command). For the interactive 4-step terminal wizard and `redd` CLI command, install the companion [`@iyowei/redd-cli`](https://www.npmjs.com/package/@iyowei/redd-cli) package.

## Design Model: Declarative Source + Domain Compiler

`@iyowei/redd` is the domain compiler behind `redd`. Rather than hand-maintaining `redis.conf`, deprecated `rename-command` rules, host sysctls, and backup scripts across servers, you keep only a compact declarative `DeployManifest` (`redis-<name>.json`) alongside its 1:1 non-sensitive companion lock (`<stem>.lock.json`). Hand-written `overrides` and `fingerprint` fields are rejected up front.

- **Git-safe declarative source & companion lock**: `<stem>.lock.json` (`0644`, symlink- and hard-link-lock guarded) stores only non-sensitive metadata (the 12-hex `fingerprint`, target coordinates, system ACL usernames, and `provisionedApps` entries). Zero passwords ever touch the lock file or global XDG state index.
- **Zero-plaintext runtime configs & split credentials**: Podman/Docker bundles separate non-sensitive `.env` (safely overwritten on re-compile) from `0600` `.env.secrets` (server-held; emitted **only** on initial provisioning, `bootstrap: true`, or `--new-fingerprint`). Secondary updates, incremental additions, `--rotate`, and `--rotate-all` keep `dist/` 100% zero-plaintext. `users.acl.tmpl`, `redis.conf`, and `sentinel.conf.init` contain zero static passwords; container startup and host-side `make acl-reload` / `.\redd.cmd acl-reload` render `/run/redd/users.acl`, `/run/redd/repl-auth.conf`, and `/run/redd/probe.pass` at runtime via stdin. Kubernetes bundles omit `create-secret.sh` on secondary updates or `existingSecret` runs and emit a zero-plaintext `patch-secret-apps.sh` when adding apps. Newly minted credentials are returned once via `result.ephemeralCredentials`.
- **Upgrades travel with the compiler**: `generateBundle()` deterministically compiles that source into a self-contained Podman / Docker or Helm bundle; when the compiler evolves with stronger hardening or ops practices, upgrade and re-compile from the same manifest to sync updates cleanly while application repositories only consume Redis URIs.

## Features

- **4 production topologies**: `single` (Podman standalone), `sentinel` (Podman 3-node primary/replica + 3 Sentinels), `k8s-single` (Helm 1-replica StatefulSet), and `k8s-sentinel` (Helm 3-replica Redis StatefulSet + 3-replica Sentinel StatefulSet). Optional `NetworkPolicy` (`k8s.enableNetworkPolicy`) works on both `k8s-single` and `k8s-sentinel`, while dual `PodDisruptionBudget` resources (`minAvailable: 2` for Redis and Sentinel) apply to `k8s-sentinel`.
- **4 persistence modes**: `memory-only` (default cache profile), `rdb` (snapshot schedules), `aof` (`appendfsync everysec` with RDB preamble), and `hybrid` (RDB + AOF).
- **Deterministic hardware & 4-layer kernel sizing**: computes COW-aware `maxmemory` in exact bytes (reserving 30%-40% RAM on persistent modes for `BGSAVE`/AOF rewrite spikes), core-reserving `io-threads` (`1` below 4 cores; up to `min(8, floor(cpuCores) - 1)` at `>= 4` cores), `activedefrag` at `>= 2` cores and `>= 2 GB` RAM, `lazyfree` and `jemalloc-bg-thread` at `>= 2` cores, Guaranteed QoS (`requests == limits`) for the Redis Kubernetes StatefulSet, and aligned Linux VM + PVE hypervisor kernel sysctl values.
- **Official image, zero-plaintext config & Redis 8 ACL v2**: targets official `redis:8.12.1` (customizable via `imageName` / `imageTag`, supporting `@sha256:` digest pinning) with zero custom image builds. Disables anonymous access (`user default off`) and replaces deprecated `rename-command` with least-privilege ACL accounts (`admin`, `probe`, `backup`, plus `repl` and `sentinel` in Sentinel topologies, alongside per-app accounts with optional `keyPrefix` scoping, `readOnly` mode, declarative cross-app read-only `subscribeChannels` selectors `(+subscribe +unsubscribe &<channel>)`, and `-@dangerous -@admin` covering Redis 8 built-in module commands). Containers load secrets via `env_file: [./.env.secrets]` (`0600`), render runtime ACL/probe/repl files under `/run/redd/`, drop privileges to UID `999` (`redis`) as PID 1 via `gosu` / `su-exec`, and emit bounded `json-file` logs.
- **12-char hex fingerprint isolation & hardened state**: embeds a 12-char hex fingerprint into bundle directories, container names, volumes, networks, backup paths, macOS `LaunchAgent` plists, and Windows Task Scheduler jobs (`ReddRedisBackup-<fingerprint>`). Windows nodes (`nodes[].os: 'windows'`) emit native PowerShell (`redd.ps1`, UTF-8 BOM + CRLF, compatible with PowerShell 5.1 & 7+ and both Podman Desktop / Docker Desktop) and `redd.cmd` operations scripts with `icacls` SID ACL tightening, stdin-piped `acl-reload` / `add-app` / `apply-secrets`, and .NET `GZipStream` backup/restore. Companion locks (`<stem>.lock.json`) and global XDG index writes are protected by a hard-link exclusive lock with stale-lock reclamation, ancestor-chain symlink guards, and atomic staging rollback.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- Zero third-party runtime dependencies (built-in runtime APIs only).
- Full TypeScript declarations (`dist/index.d.ts`) and bundled Podman / Helm templates (`assets/template/`) shipped alongside the ESM bundle.

## Installation

```shell
npm install @iyowei/redd
bun add @iyowei/redd
```

## Quick start (TypeScript)

```ts
import {
  type DeployManifest,
  type HardwareSpec,
  computeSizing,
  generateBundle,
  validateManifest,
} from '@iyowei/redd';

const hardware: HardwareSpec = {
  cpuCores: 4,
  memoryGb: 8,
  diskGb: 100,
  workload: 'balanced',
};

const manifest: DeployManifest = {
  mode: 'single',
  name: 'shared',
  hardware,
  persistence: 'aof',
  apps: [
    { name: 'api', user: 'apiuser', keyPrefix: 'app:' },
    { name: 'analytics', user: 'rouser', keyPrefix: 'app:', readOnly: true },
  ],
  nodes: [
    {
      name: 'main',
      os: 'linux',
      bindIp: '127.0.0.1',
      backupDir: '/var/backups/redd',
    },
  ],
};

// 1. Validate manifest strictly (throws ConfigError on invalid input or injection)
const warnings = validateManifest(manifest, 'en');

// 2. Preview deterministic hardware & 4-layer kernel sizing
const sizing = computeSizing(hardware, {
  persistence: manifest.persistence,
  locale: 'en',
});
console.log(sizing.formulaSummary, warnings);

// 3. Dry-run bundle generation without writing files (set dryRun: false to emit)
const result = generateBundle({
  workDir: process.cwd(),
  manifest,
  manifestPath: './redis-shared.json',
  dryRun: true,
  locale: 'en',
});

console.log('Fingerprint:', result.fingerprint);
console.log('Companion lock:', result.lockFile);
console.log('Maxmemory (MiB):', result.sizing.maxmemoryMb);
console.log('Backup dirs:', result.backupDirs);
```

## Public API surface

| Export                                                                                                          | Purpose                                                                                                                                                                                                                                              |
| --------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generateBundle(options?)`                                                                                      | End-to-end orchestrator: validate manifest, derive sizing, commit non-sensitive `<stem>.lock.json` + global XDG index (symlink-guarded), render bilingual (`locale?: ReddLocale`) Podman or Helm bundles, and return one-time `ephemeralCredentials` |
| `validateManifest(manifest, locale?)`                                                                           | Strict whitelist & DNS-1123 validator (rejects unknown fields, manual `fingerprint`/`overrides`, path traversal, and Shell/YAML/XML injection; warns on manifest plaintext secrets; supports `@sha256:` image digest pinning)                        |
| `computeSizing(hw, options?)`                                                                                   | Deterministic formula engine deriving COW-aware `maxmemory` (exact bytes), `io-threads`, `activedefrag` / `lazyfree` / `jemalloc-bg-thread`, `maxclients`, `tcp-backlog`, `ulimit nofile`, Guaranteed QoS K8s resources, and VM + PVE sysctls        |
| `recommendSafePort(rng?)` / `digitalRoot(n, locale?)`                                                           | Recommend a 5-digit safe port (`10002-29997`) whose digital root is `3 / 6 / 9`, excluding K8s NodePort, ephemeral, cluster-bus (`16379`), and default Sentinel (`26379`) ports                                                                      |
| `renderTemplate(templateName, rawTemplate, vars, locale?)`                                                      | Strict `{{UPPER_SNAKE}}` template renderer with `{{#zh}}`/`{{#en}}` locale block stripping; rejects missing keys or leftover braces while preserving Go/Helm `{{.Field}}` expressions                                                                |
| `parseSshInput(raw, field?, locale?)` / `resolveServerBackupDir(...)` / `resolveServerStackDir(...)`            | SSH command sanitizer (rejects shell metacharacters and `-F`/`-J`) and idempotent fingerprint-scoped remote backup and stack path builders (with service-prefix deduplication)                                                                       |
| `readInstanceLock(...)` / `writeInstanceLock(...)` / `deriveCompanionLockPath(...)` / `withStateLock(...)`      | Non-sensitive Schema v2 companion lock & `--global-only` lock helpers (`deriveGlobalOnlyLockPath`, `assertSafeStateDir`, `assertSafeStateFile`, `writeSecretFile`)                                                                                   |
| `resolveTemplateRoot(...)` / `copyTemplateFile(...)` / `readTemplateFile(...)` / `resolveTemplateFilePath(...)` | Bundled template asset locator (honors `overrideDir` > `REDD_TEMPLATE_DIR` > `assets/template/` > `template/`) with path-escape guards and dotfile carrier restoration (`env.tmpl` / `env.secrets.tmpl` / `_helmignore`)                             |
| `ConfigError` / `SizingError` / `TemplateRenderError`                                                           | Structured domain errors                                                                                                                                                                                                                             |

> Fine-grained helpers, locale types, and validation constants (`ReddLocale`, `HARDWARE_BOUNDS`, `RESERVED_ACL_USERS`, `InstanceLock`, `EphemeralCredentials`, `SAFE_ABS_PATH_RE`, `SAFE_WIN_ABS_PATH_RE`, `validateAppInput`, `validateNodeBindIp`, `validateSafeAbsPath`, `ASSET_CARRIERS`, `randomAlnumSecret`, etc.) are exported from the same root entry; see the bundled `dist/index.d.ts` for the complete typed signature list.

## Bundled template assets

Published packages ship the full set of parameterized template assets under `assets/template/` (corresponding to [`packages/redd/template/`](https://github.com/iyowei/clis/tree/main/packages/redd/template) in source). At build time, `scripts/build-assets.ts` (the package asset build script) generates `assets/manifest.json` so the runtime can verify the template anchor before loading files.

### Asset layout & dotfile carrier restoration

Per the bundled build manifest `assets/manifest.json`, the 33 template files are grouped into three directories:

| Asset directory | Files | Templates and output purpose                                                                                                                                                                                                                                                                                                                                                                                             |
| --------------- | ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `podman/`       | `13`  | Podman / Docker standalone and Sentinel topology templates: `podman-compose.yml.tmpl`, `redis.conf.tmpl`, `sentinel.conf.tmpl`, `env.tmpl`, `env.secrets.tmpl`, `Makefile.tmpl`, `tune-linux-host.sh.tmpl`, `backup.sh.tmpl`, `restore.sh.tmpl`, `bench.sh.tmpl`, macOS scheduled backup `redis-backup.plist.tmpl`, and Windows native ops `redd.ps1.tmpl` & `redd.cmd.tmpl`                                             |
| `helm/`         | `18`  | Self-contained Kubernetes Helm chart and script templates: `Chart.yaml`, `_helmignore`, `values.yaml`, `values.generated.yaml.tmpl`, `create-secret.sh.tmpl`, `patch-secret-apps.sh.tmpl`, `deploy.sh.tmpl`, plus `templates/` manifests for Redis and Sentinel `StatefulSet`, `Service` (headless, Redis, and Sentinel), `ConfigMap`, `Secret`, `PodDisruptionBudget`, `NetworkPolicy`, `_helpers.tpl`, and `NOTES.txt` |
| `schema/`       | `2`   | Deployment manifest JSON Schema (`deploy.schema.json`) and 1C2G starter example (`redis-1c2g.example.json`)                                                                                                                                                                                                                                                                                                              |

To prevent npm, yarn, pnpm, or bun from silently stripping dotfiles during pack or unpack, the build maps `.env.tmpl` to `env.tmpl`, `.env.secrets.tmpl` to `env.secrets.tmpl`, and `.helmignore` to `_helmignore` through the single-source `ASSET_CARRIERS` table. At runtime, `resolveTemplateFilePath`, `readTemplateFile`, and `copyTemplateFile` prefer the dotless carrier name and restore the original filename, while enforcing path-traversal, absolute-path, drive-prefix, NUL-byte, and target-symlink guards.

### `REDD_TEMPLATE_DIR` override

- `REDD_TEMPLATE_DIR`: Optional absolute or relative directory overriding the bundled `assets/template/` root when `generateBundle({ templateDir })` or `resolveTemplateRoot(overrideDir)` is not explicitly passed. Resolution precedence is `overrideDir` > `REDD_TEMPLATE_DIR` > `assets/template/` > `template/`.

## Documentation

- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [redd documentation & ADRs](https://github.com/iyowei/clis/blob/main/packages/redd/docs/README.md)
- [Generator, manifest & sizing formulas design](https://github.com/iyowei/clis/blob/main/packages/redd/docs/designs/generator-and-formulas.md)
- [Non-sensitive state & split credentials ADR (0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [CLI companion package (`@iyowei/redd-cli`)](https://github.com/iyowei/clis/blob/main/packages/redd-cli/README.md)

## Development

Environment setup, monorepo scripts, and CI gates: see the [development guide](https://github.com/iyowei/clis/blob/main/docs/development.md).

## License

MIT

# @iyowei/codd

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/codd)](https://www.npmjs.com/package/@iyowei/codd)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/codd)](https://www.npmjs.com/package/@iyowei/codd)
![node](https://img.shields.io/node/v/%40iyowei%2Fcodd)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/codd/README.zh-CN.md)

Programmable API and template assets for template-driven MongoDB 9.0 provisioning on Podman (Linux / macOS) and Kubernetes (Helm): deterministic hardware sizing formulas, strict manifest validation, zero-plaintext local companion locks, and 100% collision-free fingerprint isolation.

This package is a **pure programmable library** (no `bin` command). For the interactive terminal wizard and `codd` CLI command, install [`@iyowei/codd-cli`](https://www.npmjs.com/package/@iyowei/codd-cli).

## Design Model: Declarative Source + Domain Compiler

`@iyowei/codd` is the domain compiler behind `codd`. Instead of maintaining hand-edited `podman-compose.yml`, `mongod.conf`, kernel sysctl scripts, and backup tooling across hosts, you keep only a compact declarative `DeployManifest` (`mongodb-<name>.json`) alongside its 1:1 non-sensitive companion lock (`<stem>.lock.json`). Hand-written `overrides` and `fingerprint` fields are rejected up front.

- **Git-safe declarative source & companion lock**: `<stem>.lock.json` (`0644`, symlink- and hard-link-lock guarded) persists only non-sensitive metadata (the 12-hex `fingerprint`, target coordinates, system account names, `primaryAppDb`, and `provisionedApps` entries). No password or `keyFile` is ever written to the lock file or the global XDG state index.
- **Physical credential split & one-time delivery**: Podman bundles separate non-sensitive `.env` (safely overwritten on re-compile) from `0600` `.env.secrets` (server-held; emitted **only** on initial provisioning, `bootstrap: true`, or `--new-fingerprint`). Secondary updates, incremental additions, `--rotate`, and `--rotate-all` keep `dist/` 100% zero-plaintext; Kubernetes bundles omit `create-secret.sh` on secondary updates or `existingSecret` runs and emit a zero-plaintext `patch-secret-apps.sh` when adding apps. Newly minted credentials are returned once via `result.ephemeralCredentials`.
- **Upgrades travel with the compiler**: Calling `generateBundle()` deterministically compiles the manifest into a self-contained Podman or Helm bundle with derived WiredTiger cache/connection/oplog/compression limits, MongoDB 9.0 per-CPU TCMalloc host tuning (`tune-linux-host.sh`), least-privilege accounts, and containerized backup + Unix-socket sandbox restore drills (`backup.ts` / `drill.ts`). Application repositories consume only connection URIs.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- Zero third-party runtime dependencies (built-in runtime APIs only).
- Full TypeScript declarations shipped alongside the ESM bundle.

## Installation

```shell
npm install @iyowei/codd
bun add @iyowei/codd
```

## Quick start (TypeScript)

```ts
import {
  type DeployManifest,
  computeSizing,
  generateBundle,
  validateManifest,
} from '@iyowei/codd';

const manifest: DeployManifest = {
  mode: 'single',
  name: 'shared',
  hardware: {
    cpuCores: 4,
    memoryGb: 8,
    diskGb: 100,
    workload: 'balanced',
  },
  apps: [
    { db: 'orders', user: 'ordersu' },
    { db: 'billing', user: 'billu' },
  ],
  nodes: [
    {
      name: 'main',
      os: 'linux',
      bindIp: '127.0.0.1',
      backupDir: '/home/ops/srv/backups',
    },
  ],
};

// 1. Validate manifest strictly (throws ConfigError on invalid input or injection)
const warnings = validateManifest(manifest);

// 2. Preview deterministic hardware sizing formulas
const sizing = computeSizing(manifest.hardware!);
console.log(sizing.formulaSummary, warnings);

// 3. Emit collision-free deployment bundle(s) and non-sensitive companion lock
const result = generateBundle({
  workDir: process.cwd(),
  manifest,
  manifestPath: './mongodb-shared.json',
  outDir: './dist',
});

console.log('Fingerprint:', result.fingerprint);
console.log('Companion lock (Git-safe):', result.lockFile);
console.log('Bundles:', result.bundleDirs);
console.log(
  'One-time credentials:',
  result.ephemeralCredentials?.reason ?? 'none',
);
```

## Public API surface

| Export                                                                              | Purpose                                                                                                                                                                                                    |
| ----------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generateBundle(options)`                                                           | End-to-end orchestrator: validate manifest, derive sizing, commit non-sensitive `<stem>.lock.json` + global XDG index (symlink-guarded), render bilingual Podman or Helm bundle(s) (`locale?: CoddLocale`) |
| `validateManifest(manifest, locale?)`                                               | Strict whitelist & DNS-1123 validator (rejects unknown fields, path traversal, and Shell/YAML/XML injection; warns on manifest plaintext secrets; supports `@sha256` image digest pinning)                 |
| `computeSizing(hardware, locale?)`                                                  | Deterministic formula engine deriving WiredTiger cache, connection ceiling, oplog, zstd/snappy compression, and `ulimit` (`nofile` capped at `262144`)                                                     |
| `computeAppPoolBudget(maxConns, appCount, locale?)`                                 | Derives safe per-app `maxPoolSize` budget for shared multi-DB instances (reserves 20% system connections + 2 SDAM sockets/app, warning when tight)                                                         |
| `recommendSafePort(rng?)` / `digitalRoot(n)`                                        | Recommend a 5-digit safe port (`10002-29997`) whose digital root is `3 / 6 / 9`, excluding common scan and system port ranges                                                                              |
| `renderTemplate(name, raw, vars)`                                                   | Strict `{{TOKEN}}` template renderer rejecting missing keys or leftover braces                                                                                                                             |
| `parseSshInput(raw)` / `resolveServerBackupDir(...)` / `resolveServerStackDir(...)` | SSH command sanitizer and idempotent fingerprint-scoped path builders (with service-prefix deduplication)                                                                                                  |
| `readInstanceLock(...)` / `writeInstanceLock(...)` / `deriveCompanionLockPath(...)` | Non-sensitive Schema v2 companion lock & `--global-only` lock helpers (`withStateLock`, `deriveGlobalOnlyLockPath`, `writeSecretFile`)                                                                     |
| `migrateDatabase(...)` / `loadCoddMigrationTarget(...)`                             | Safe MongoDB database migration engine supporting live URI, SSH tunnels, offline archives, and v2 companion lock target resolution                                                                         |
| `resolveTemplateRoot(...)` / `copyTemplateFile(...)` / `readTemplateFile(...)`      | Bundled template asset locator (honors `overrideDir` > `CODD_TEMPLATE_DIR` > `assets/template/`, restoring carrier names `_dockerignore` / `env.tmpl` / `env.secrets.tmpl` / `_helmignore`)                |
| `assertBunEngineCompatible(range, current)`                                         | Pure helper to explicitly check Bun version compatibility against a target semver range (`>=`, `^`, `~`, or bare floor treated as `>=`)                                                                    |
| `ConfigError` / `SizingError` / `TemplateRenderError` / `MigrateError`              | Structured domain errors                                                                                                                                                                                   |

> Fine-grained helpers, locale types, and validation constants (`CoddLocale`, `HARDWARE_BOUNDS`, `InstanceLock`, `EphemeralCredentials`, `randomAlnumSecret`, `validateAppInput`, etc.) are exported from the same root entry; see the bundled `dist/index.d.ts` for the complete typed signature list.

## Environment variables

- `CODD_TEMPLATE_DIR`: Optional absolute or relative directory overriding the bundled `assets/template/` root when `generateBundle({ templateDir })` / `resolveTemplateRoot(overrideDir)` is not explicitly passed.

## Development

Environment setup, monorepo scripts, and CI gates: see the [development guide](https://github.com/iyowei/clis/blob/main/docs/development.md).

## Documentation

- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [codd documentation & ADRs](https://github.com/iyowei/clis/blob/main/packages/codd/docs/README.md)
- [Generator & formulas design](https://github.com/iyowei/clis/blob/main/packages/codd/docs/designs/generator-and-formulas.md)
- [Non-sensitive state & split credentials ADR (0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [CLI companion package (`@iyowei/codd-cli`)](https://github.com/iyowei/clis/blob/main/packages/codd-cli/README.md)

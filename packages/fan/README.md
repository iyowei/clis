# @iyowei/fan

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/fan)](https://www.npmjs.com/package/@iyowei/fan)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/fan)](https://www.npmjs.com/package/@iyowei/fan)
![node](https://img.shields.io/node/v/%40iyowei%2Ffan)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/fan/README.zh-CN.md)

Programmable API for reading and manually controlling Apple Silicon / Mac fan speeds via AppleSMC IOKit with zero third-party runtime dependencies, requiring no Macs Fan Control installation. Mutating operations (`set`, `max`, `min`, `auto`, `setBoostTemp`) pre-validate and automatically persist target configurations to `/Library/Application Support/iyowei-fan/state.json` by default (failing fast without modifying hardware if `state.json` is corrupt, and attempting to roll back hardware state if persisting fails with a non-`PERMISSION_DENIED` error; passing `persist: false` on `set`/`max`/`min`/`auto` applies a temporary override and surfaces a `STATE_CORRUPT` warning when corrupt), and persisted writes (`set`, `max`, `min`, `auto` without `persist: false`, plus always-persisted `setBoostTemp`) automatically ensure the `com.iyowei.fan` `LaunchDaemon` is installed and up to date: both persisted `auto` and `floor` (`set` / `min` without `fixed: true`) share a configurable linear thermal boost curve (**intentionally aggressive by default**: start temp `boostTempC` default `45°C`, full-speed temp `boostFullTempC` default `63°C`; allowed start temp `30–85°C`, full-speed temp `35–95°C`, min span `5°C`, tunable anytime via `setBoostTemp`) that ramps linearly up to `maxRpm` (`auto` allows `0 RPM` idle and releases back to macOS `auto` at `boostTempC - 3°C`, while `fixed: true` locks a constant RPM), releases fans back to system `auto` on lid close (without an external display), system sleep, and background `DarkWake` (preserving speeds in docked external-display clamshell mode and active-session idle display sleep), then restores saved speeds on lid open / wake and boot.

This package is a **pure programmable library** (no `bin` command). For the CLI tool (`fan`), install [`@iyowei/fan-cli`](https://www.npmjs.com/package/@iyowei/fan-cli) (`fan max`, `fan set 4000`, `fan set 30%`, `fan auto`).

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- **Host platform**: macOS only (`package.json` declares `"os": ["darwin"]`, so package managers reject installation on Linux/Windows with `EBADPLATFORM`; see [ADR 0032](https://github.com/iyowei/clis/blob/main/docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)). Targets `arm64` / `x86_64` Macs with AppleSMC (`IOKit`), powered by the bundled native Universal Mach-O helper (`assets/bin/fan-helper`) with **zero Python or Xcode Command Line Tools dependency** (recompiling `native/*.c` from source requires macOS + Apple `clang`, while Linux/Windows contributors in a monorepo checkout can still run pure-TS unit and SHA-256 integrity checks); the first persisted write (`set`, `max`, `min`, `auto`, `setBoostTemp`) or daemon install invokes `/usr/bin/sudo` once to start the root `LaunchDaemon` (and `uninstallPersistDaemon` uses `/usr/bin/sudo` once to stop and remove it), and subsequent writes (`set`, `max`, `min`, `auto`, `setBoostTemp`, `--once`, `apply`) communicate over a restricted local Unix domain socket (`/Library/Application Support/iyowei-fan/fan.sock`, allowlisted bounds-checked commands only, mutual peer credential verification for `root` / `admin` group via `getpeereid`) with no repeated `sudo` prompts (falling back to `/usr/bin/sudo` only when the daemon is not installed or its IPC socket is unavailable, `ipc_unavailable`).
- **Zero third-party runtime dependencies**: uses built-in `node:` modules and macOS system frameworks only.

## Installation

```shell
npm install @iyowei/fan
bun add @iyowei/fan
```

## Quick start

```ts
import { createFanController, isFanError } from '@iyowei/fan';

const fan = createFanController();

try {
  const report = fan.status();
  for (const item of report.fans) {
    console.log(
      `Fan ${item.index}: ${item.actualRpm} RPM (target ${item.targetRpm}, ${item.mode})`,
    );
  }
} catch (error) {
  if (isFanError(error)) {
    console.error(error.code, error.message);
  }
}
```

## Public API surface

| Export                                                                                               | Purpose                                                                                                                                                                                                                                                                                                                                      |
| ---------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `createFanController(options?)`                                                                      | Create controller with `status`, `set`, `max`, `min`, `auto`, `apply`, and `setBoostTemp` (injectable `transport`, `stateStore`, `daemonIpc`, `ensureDaemon`, `platform`, `locale`; routes writes via local daemon IPC when ready, pre-validates `state.json` before persisting writes, and fails closed on untrusted sockets)               |
| `createAppleSmcTransport(overrides?)`                                                                | macOS AppleSMC IOKit transport via bundled native Universal Mach-O helper (`fan-helper`) and `/usr/bin/sudo` (supports `nonInteractive?: boolean`)                                                                                                                                                                                           |
| `createMacOsDaemonIpc(deps?)` / `resolveDaemonSocketPath` / `isIpcUnavailableError`                  | Passwordless local Unix domain socket IPC client for the root `LaunchDaemon` (strict allowlist protocol `v=1`, root-owner & `getpeereid` mutual verification, fail-closed trust checks)                                                                                                                                                      |
| `readPersistedState` / `mergePersistedState` / `createMacOsFanStateStore`                            | Safe symlink-checking `state.json` v1 persistence helpers (including optional `boostTempC` and `boostFullTempC`) and macOS root-shared store (supports `nonInteractive?: boolean`)                                                                                                                                                           |
| `ensurePersistDaemon` / `getPersistDaemonStatus` / `installPersistDaemon` / `uninstallPersistDaemon` | Idempotently sync and manage the `com.iyowei.fan` `LaunchDaemon` and local IPC socket (clamshell/sleep auto-stop + boot/wake restore; `install`/`uninstall`/`ensure` support `nonInteractive?: boolean`, `uninstallPersistDaemon` supports `purgeState?: boolean`; `PersistDaemonStatus` exposes `socketPath`, `ipcReady`, and `stateError`) |
| `parseSpeedSpec(input)` / `resolveTargetRpm(fan, spec)` / `computePercent(...)`                      | Pure RPM and percentage parsing, clamping, and range helpers                                                                                                                                                                                                                                                                                 |
| `parseBoostRangeSpec` / `parseBoostTempSpec` / `computeThermalBoostRpm` / `resolveBoostFullTempC`    | Pure thermal boost curve parsing (allowed: start temp `30–85°C`, full-speed temp `35–95°C`, min span `5°C`; accepts `start..full`, `°C`/`℃`/`c`, `0.1°C` precision, or `'default'`/`'reset'`, default `45°C..63°C`) and linear boost RPM calculation                                                                                         |
| `FanError` / `isFanError(value)`                                                                     | Structured domain error with `FanErrorCode` (`UNSUPPORTED_PLATFORM`, `SMC_UNAVAILABLE`, `SMC_COMMAND_FAILED`, `INVALID_FAN_INDEX`, `INVALID_SPEED`, `INVALID_TEMPERATURE`, `PERMISSION_DENIED`, `STATE_CORRUPT`, `DAEMON_FAILED`)                                                                                                            |
| `FanLocale` / `formatFanErrorFromDetails` / `formatSystemErrorDetail`                                | Native bilingual (`'zh' \| 'en'`) error & diagnostic formatting from structured `FanErrorDetails`                                                                                                                                                                                                                                            |

## Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Engineering documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [fan product docs & API surface](https://github.com/iyowei/clis/blob/main/packages/fan/docs/README.md)
- [CLI companion package (`@iyowei/fan-cli`)](https://github.com/iyowei/clis/blob/main/packages/fan-cli/README.md)

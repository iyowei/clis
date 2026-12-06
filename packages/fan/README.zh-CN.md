# @iyowei/fan

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/fan)](https://www.npmjs.com/package/@iyowei/fan)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/fan)](https://www.npmjs.com/package/@iyowei/fan)
![node](https://img.shields.io/node/v/%40iyowei%2Ffan)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/fan/README.md) | **中文**

用于读取与手动控制 Apple Silicon / Mac 风扇转速的可编程 API, 通过 AppleSMC IOKit 实现且零第三方运行时依赖, 无需安装 Macs Fan Control 等软件。变更操作 (`set` / `max` / `min` / `auto` / `setBoostTemp`) 默认预检并自动将目标持久化写入 `/Library/Application Support/iyowei-fan/state.json` (若持久化文件已损坏则快速失败且不改写硬件, 写入失败则在非权限拒绝错误时尝试回滚硬件状态; 在 `set` / `max` / `min` / `auto` 传入 `persist: false` 则仅临时调速并通过 `STATE_CORRUPT` 告警提示损坏), 持久化写入 (`set` / `max` / `min` / `auto` 且未传 `persist: false`, 以及固定持久化的 `setBoostTemp`) 默认自动确保内置 `LaunchDaemon` (`com.iyowei.fan`) 安装并保持最新: 持久化 `auto` 与保底下限 (`set` / `min` 且未传 `fixed: true`) 共享可配置线性积极散热温区 (**默认策略偏积极**, 起始温度 `boostTempC` 默认 `45°C`、满速温度 `boostFullTempC` 默认 `63°C`, 可调范围: 起始温度 `30–85°C`、满速温度 `35–95°C`, 间隔 `>= 5°C`, 可按需经 `setBoostTemp` 自行调温和), 核心超起始温度后沿线性曲线快速拉升至 `maxRpm` (`auto` 低负载可降至 `0 RPM` 停转, 降温至 `boostTempC - 3°C` 自动释放回 macOS 自动温控; 传 `fixed: true` 锁死恒定转速), 同时在无外接显示器合盖、进入系统睡眠与后台 `DarkWake` 期间自动将风扇交还系统 `auto` 停转 (外接屏合盖办公与亮屏会话空闲息屏保留手动转速), 开盖/唤醒与重启后自动恢复。

本包是**纯编程 API 库** (不提供 `bin` 命令); 如需直接使用 `fan` 命令行工具 (`fan max`、`fan set 4000`、`fan set 30%` 或 `fan auto`), 请安装配套包 [`@iyowei/fan-cli`](https://www.npmjs.com/package/@iyowei/fan-cli)。

## 运行要求

- **双运行时**: 支持 Bun 或 Node.js (`>= 22.18.0`)。
- **宿主机**: 仅限 macOS (`package.json` 声明 `"os": ["darwin"]`, 在 Linux / Windows 下通过包管理器安装会直接以 `EBADPLATFORM` 物理拒装, 见 [ADR 0032](https://github.com/iyowei/clis/blob/main/docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md))。面向具备 AppleSMC (`IOKit`) 的 `arm64` / `x86_64` Mac, 内置原生 Universal Mach-O 助手 (`assets/bin/fan-helper`), **零 Python 与 Xcode Command Line Tools 依赖** (从源码重编 `native/*.c` 需 macOS + Apple `clang`, 在本集合仓检出态下的 Linux / Windows 贡献者仍可运行纯 TS 单测与 SHA-256 完整性校验); 首次持久化写入 (`set` / `max` / `min` / `auto` / `setBoostTemp`) 或安装守护经 1 次 `/usr/bin/sudo` 启动 root `LaunchDaemon` (卸载守护 `uninstallPersistDaemon` 亦经 1 次 `/usr/bin/sudo` 停止并移除), 守护就绪后后续 `set` / `max` / `min` / `auto` / `setBoostTemp` / `--once` / `apply` 全部经受控本地 Unix Socket (`/Library/Application Support/iyowei-fan/fan.sock`, 白名单指令 + 双向对端凭证校验) 免重复 `sudo` 完成 (守护未装或本地 IPC 不可达 `ipc_unavailable` 时按需回退 `/usr/bin/sudo`)。
- **零第三方运行时依赖**: 仅使用 `node:` 内置模块与 macOS 系统框架。

## 安装

```shell
npm install @iyowei/fan
bun add @iyowei/fan
```

## 快速上手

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

## 公开 API 概览

| 导出                                                                                                 | 用途                                                                                                                                                                                                                                                                                        |
| ---------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `createFanController(options?)`                                                                      | 创建带 `status` / `set` / `max` / `min` / `auto` / `apply` / `setBoostTemp` 的控制器 (可注入 `transport` / `stateStore` / `daemonIpc` / `ensureDaemon` / `platform` / `locale`; 守护 IPC 就绪时免密走本地 Socket, 持久化写入前先校验 `state.json`, 异常 Socket 严格 fail-closed)            |
| `createAppleSmcTransport(overrides?)`                                                                | 基于内置原生 Universal Mach-O 助手 (`fan-helper`) 与 `/usr/bin/sudo` 的 macOS AppleSMC IOKit 底层传输 (支持 `nonInteractive?: boolean`)                                                                                                                                                     |
| `createMacOsDaemonIpc(deps?)` / `resolveDaemonSocketPath` / `isIpcUnavailableError`                  | 面向 root `LaunchDaemon` 的免密本地 Unix Domain Socket IPC 客户端 (协议 `v=1` 严格白名单、root 属主与 `getpeereid` 双向验真)                                                                                                                                                                |
| `readPersistedState` / `mergePersistedState` / `createMacOsFanStateStore`                            | 拒绝符号链接的 `state.json` v1 读写原语 (含可选 `boostTempC` 与 `boostFullTempC`) 与 macOS root 共享存储 (支持 `nonInteractive?: boolean`)                                                                                                                                                  |
| `ensurePersistDaemon` / `getPersistDaemonStatus` / `installPersistDaemon` / `uninstallPersistDaemon` | 幂等同步与管理 `com.iyowei.fan` `LaunchDaemon` 及本地 IPC Socket (合盖/睡眠停转 + 开机/唤醒恢复; `install`/`uninstall`/`ensure` 支持 `nonInteractive?: boolean`, `uninstallPersistDaemon` 支持 `purgeState?: boolean`; `PersistDaemonStatus` 暴露 `socketPath` / `ipcReady` / `stateError`) |
| `parseSpeedSpec(input)` / `resolveTargetRpm(fan, spec)` / `computePercent(...)`                      | 纯函数转速/百分比解析、限幅与区间换算                                                                                                                                                                                                                                                       |
| `parseBoostRangeSpec` / `parseBoostTempSpec` / `computeThermalBoostRpm` / `resolveBoostFullTempC`    | 纯函数积极散热双阈值解析 (可调范围: 起始温度 `30–85°C`、满速温度 `35–95°C`、间隔 `>= 5°C`, 支持 `start..full`、`°C`/`℃`/`c` 与 `0.1°C` 精度, 或 `'default'`/`'reset'`, 默认 `45°C->63°C`) 与线性温控曲线计算                                                                                |
| `FanError` / `isFanError(value)`                                                                     | 结构化领域错误与 `FanErrorCode` (`UNSUPPORTED_PLATFORM` / `SMC_UNAVAILABLE` / `SMC_COMMAND_FAILED` / `INVALID_FAN_INDEX` / `INVALID_SPEED` / `INVALID_TEMPERATURE` / `PERMISSION_DENIED` / `STATE_CORRUPT` / `DAEMON_FAILED`)                                                               |
| `FanLocale` / `formatFanErrorFromDetails` / `formatSystemErrorDetail`                                | 源头原生中英双语 (`'zh' \| 'en'`) 与基于结构化 `FanErrorDetails` 的错误文案格式化原语                                                                                                                                                                                                       |

## 文档入口

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [fan 产品文档与 API 面设计](https://github.com/iyowei/clis/blob/main/packages/fan/docs/README.md)
- [CLI 薄壳包 (`@iyowei/fan-cli`)](https://github.com/iyowei/clis/blob/main/packages/fan-cli/README.zh-CN.md)

# @iyowei/codd

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/codd)](https://www.npmjs.com/package/@iyowei/codd)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/codd)](https://www.npmjs.com/package/@iyowei/codd)
![node](https://img.shields.io/node/v/%40iyowei%2Fcodd)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/codd/README.md) | **中文**

模板化 MongoDB 9.0 部署装配的可编程 API 与模板资产包, 面向 Podman (Linux / macOS) 与 Kubernetes (Helm): 根据硬件规格确定性推算 WiredTiger 缓存、连接数、oplog、全链路压缩与句柄上限, 采用本地零明文伴生锁与 `.env`/`.env.secrets` 凭据物理拆分, 输出 100% 零命名冲突的自包含部署包。

本包是**纯编程 API 库** (不提供 `bin` 命令); 交互式终端向导与 `codd` 命令行工具请安装配套包 [`@iyowei/codd-cli`](https://www.npmjs.com/package/@iyowei/codd-cli)。

## 设计模型: 声明式源码 + 领域编译器

`@iyowei/codd` 是 `codd` 背后的 MongoDB 9.0 领域编译器引擎。调用方与 `infra` 仓库只需维护一份极简的声明式 `DeployManifest` (`mongodb-<name>.json`) 及其一对一的无敏伴生锁 (`<stem>.lock.json`), 不再跨主机维护散落的 `podman-compose.yml`、`mongod.conf` 与调优备份脚本 (禁止手写 `overrides` 与 `fingerprint`)。

- **可安全入库的声明式源码与伴生锁**: `<stem>.lock.json` (`0644`, 带符号链接边界守卫与硬链排他写锁) 仅持久记录非敏感元数据 (12 位实例指纹、目标节点摘要、系统账号名、`primaryAppDb` 与 `provisionedApps` 列表), 绝不落盘任何密码或 `keyFile`。
- **运行时凭据物理拆分与一次性交付**: Podman 部署包严格拆分非敏感 `.env` (二次更新可随时安全覆盖) 与 `0600` `.env.secrets` (**仅**首次建库、`bootstrap: true` 或 `--new-fingerprint` 产出, 服务器长期持有; 二次更新、增量加库与 `--rotate`/`--rotate-all` 产出的 `dist/` 均 100% 零明文); Kubernetes 二次更新与 `existingSecret` 场景不再产出 `create-secret.sh`, 增量加库时产出零明文 `patch-secret-apps.sh`。新生成的凭据仅通过 `result.ephemeralCredentials` 一次性返回。
- **最佳实践随编译器演进**: `generateBundle()` 将声明确定性地编译为自包含 Podman 或 Helm 运行套件, 统一收口 WiredTiger 缓存/连接/oplog/压缩公式、MongoDB 9.0 per-CPU TCMalloc 内核调优 (`tune-linux-host.sh`)、最小权限隔离账号以及容器化备份与 Unix Socket 沙箱零污染演练 (`backup.ts` / `drill.ts`)。升级本包后用同一份声明重新编译即可平滑同步, 业务仓库只需消费连接串。

## 要求

- **双运行时**: Bun 与 Node.js 均可直接导入 (`engines.node >= 22.18.0`)。
- 零第三方运行时依赖 (仅使用运行时内置能力)。
- 随包提供完整 TypeScript 类型声明 (`.d.ts`) 与模板资产 (`assets/template/`)。

## 安装

```shell
npm install @iyowei/codd
bun add @iyowei/codd
```

## 快速上手 (TypeScript)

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

// 1. 严格清单校验 (拦截未知字段、路径穿越与 Shell/YAML/XML 注入)
const warnings = validateManifest(manifest);

// 2. 确定性公式推导
const sizing = computeSizing(manifest.hardware!);
console.log(sizing.formulaSummary, warnings);

// 3. 输出带唯一指纹的部署包并写入无敏伴生锁 (<stem>.lock.json)
const result = generateBundle({
  workDir: process.cwd(),
  manifest,
  manifestPath: './mongodb-shared.json',
  outDir: './dist',
});

console.log('实例指纹:', result.fingerprint);
console.log('无敏伴生锁 (可提交 Git):', result.lockFile);
console.log('部署包目录:', result.bundleDirs);
console.log('本次一次性凭据原因:', result.ephemeralCredentials?.reason ?? '无');
```

## 公共 API 一览

| 导出符号                                                                            | 用途                                                                                                                                                                  |
| ----------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generateBundle(options)`                                                           | 主编排入口: 校验清单、推导公式、落盘无敏伴生锁 `<stem>.lock.json` 并登记全局 XDG 索引 (带符号链接守卫), 按 `locale?: CoddLocale` 渲染双语 Podman 或 Helm 自包含部署包 |
| `validateManifest(manifest, locale?)`                                               | 严格白名单与 DNS-1123 校验器 (拦截未知字段、路径穿越及 Shell/YAML/XML 注入; 清单手写明文口令触发安全告警; 支持 `@sha256` 镜像摘要钉死)                                |
| `computeSizing(hardware, locale?)`                                                  | 硬件与负载公式推导引擎 (计算 `WT_CACHE_GB`、最大连接数、`oplogSizeMB`、压缩算法与 `ulimit`, `nofile` 上限 `262144`)                                                   |
| `computeAppPoolBudget(maxConns, appCount, locale?)`                                 | 多业务共享实例单应用 `maxPoolSize` 安全预算推导 (扣除 20% 系统预留与每应用 2 条 SDAM 监控连接, 吃紧时返回双语告警)                                                    |
| `recommendSafePort(rng?)` / `digitalRoot(n)`                                        | 随机推荐数根为 `3 / 6 / 9` 的 5 位安全监听端口 (`10002-29997`), 自动排除扫描段与系统保留段                                                                            |
| `renderTemplate(name, raw, vars)`                                                   | 严格 `{{TOKEN}}` 模板渲染器, 缺参或残留花括号立即抛 `TemplateRenderError`                                                                                             |
| `parseSshInput(raw)` / `resolveServerBackupDir(...)` / `resolveServerStackDir(...)` | SSH 连接串净化提取器与幂等指纹路径归一化工具 (自动去除服务前缀重复)                                                                                                   |
| `readInstanceLock(...)` / `writeInstanceLock(...)` / `deriveCompanionLockPath(...)` | Schema v2 无敏伴生锁与 `--global-only` 锁读写原语 (`withStateLock`、`deriveGlobalOnlyLockPath`、`writeSecretFile`)                                                    |
| `migrateDatabase(...)` / `loadCoddMigrationTarget(...)`                             | 安全 MongoDB 数据迁移引擎, 支持在线 URI、SSH 隧道、离线归档及基于无敏伴生锁的目标端解析                                                                               |
| `resolveTemplateRoot(...)` / `copyTemplateFile(...)` / `readTemplateFile(...)`      | 内置模板资产定位 (优先级 `overrideDir` > `CODD_TEMPLATE_DIR` > `assets/template/`) 与无点载体名 (`_dockerignore` / `env.tmpl` / `env.secrets.tmpl` / `_helmignore`)   |
| `assertBunEngineCompatible(range, current)`                                         | 纯校验辅助函数, 显式核对当前 Bun 版本是否满足目标语义化版本范围 (支持 `>=` / `^` / `~` 及默认按 `>=` 处理的无前缀下限)                                                |
| `ConfigError` / `SizingError` / `TemplateRenderError` / `MigrateError`              | 结构化领域错误类型                                                                                                                                                    |

> 其余细粒度校验、双语类型与辅助符号 (`CoddLocale`、`HARDWARE_BOUNDS`、`InstanceLock`、`EphemeralCredentials`、`randomAlnumSecret`、`validateAppInput` 等) 同样从根入口导出, 完整类型签名以随包 `dist/index.d.ts` 为准。

## 环境变量

- `CODD_TEMPLATE_DIR`: 未显式传入 `templateDir` / `overrideDir` 时, 用于覆盖内置 `assets/template/` 模板根目录的自定义路径。

## 开发

环境准备、常用命令、双运行时验证与提交钩子, 见 [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)。

## 文档

- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [codd 产品文档与包级 ADR (0012-0018)](https://github.com/iyowei/clis/blob/main/packages/codd/docs/README.md)
- [生成器与科学公式详解](https://github.com/iyowei/clis/blob/main/packages/codd/docs/designs/generator-and-formulas.md)
- [无敏伴生状态与凭据物理拆分决策 (ADR 0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [配套命令行包 (`@iyowei/codd-cli`)](https://github.com/iyowei/clis/blob/main/packages/codd-cli/README.zh-CN.md)

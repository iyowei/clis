# @iyowei/redd

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/redd)](https://www.npmjs.com/package/@iyowei/redd)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/redd)](https://www.npmjs.com/package/@iyowei/redd)
![node](https://img.shields.io/node/v/%40iyowei%2Fredd)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/redd/README.md) | **中文**

`@iyowei/redd` 是面向 Podman / Docker (Linux / macOS / Windows) 与 Kubernetes (Helm) 的模板化 Redis 8 高性能部署装配可编程 API 与模板资产包: 根据硬件规格与持久化模式确定性推算 `maxmemory`、线程、连接与四层内核参数, 采用本地零明文伴生锁、`.env`/`.env.secrets` 凭据物理拆分与 Redis 8 ACL v2 最小权限体系, 输出 100% 零命名冲突的自包含部署包。

本包为**纯可编程 API 库** (不提供 `bin` 命令); 如需 4 步交互式终端向导与 `redd` 命令行工具, 请安装伴生 CLI 包 [`@iyowei/redd-cli`](https://www.npmjs.com/package/@iyowei/redd-cli)。

## 设计模型: 声明式源码 + 领域编译器

`@iyowei/redd` 是 `redd` 背后的 Redis 8 领域编译器引擎。调用方与 `infra` 仓库只需维护一份紧凑的声明式 `DeployManifest` (`redis-<name>.json`) 及其一对一无敏伴生锁 (`<stem>.lock.json`), 不必跨机手写 `redis.conf`、`rename-command`、内核 `sysctl` 或备份脚本 (禁止手写 `overrides` 与 `fingerprint`)。

- **可安全入库的声明式源码与伴生锁**: `<stem>.lock.json` (`0644`, 带祖先链软链守卫与硬链排他写锁) 仅保存非敏感元数据 (12 位实例指纹、目标节点摘要、系统 ACL 用户名与 `provisionedApps` 列表), 绝不落盘任何明文口令。
- **零明文配置与运行时凭据拆分**: Podman / Docker 部署包严格拆分纯无敏 `.env` (随时覆写) 与 `0600` `.env.secrets` (**仅**首次建库、`bootstrap: true` 或 `--new-fingerprint` 产出, 服务器长期持有; 二次更新、增量加应用与 `--rotate`/`--rotate-all` 产出的 `dist/` 均 100% 零明文)。`users.acl.tmpl`、`redis.conf`、`sentinel.conf.init` 均不含静态密码, 容器启动与宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` 经 stdin 渲染 `/run/redd/users.acl`、`/run/redd/repl-auth.conf` 与 `/run/redd/probe.pass`; Kubernetes 二次更新或 `existingSecret` 场景不产出 `create-secret.sh`, 增量加应用时产出零明文 `patch-secret-apps.sh`。新凭据仅经 `result.ephemeralCredentials` 一次性返回。
- **最佳实践随编译器演进**: `generateBundle()` 将声明确定性地编译为自包含 Podman / Docker 或 Helm 运行套件; 当编译器演进出更严谨的加固与运维策略时, 升级后用同一份声明重新编译同步即可, 业务仓库只需消费 Redis 连接串。

## Redis 8 模板化装配特性 (Podman / Kubernetes)

- **四套生产拓扑**: 支持 `single` (Podman 单机)、`sentinel` (Podman 3 节点 1 主 2 从 + 3 哨兵高可用)、`k8s-single` (Helm 单副本 `StatefulSet`) 与 `k8s-sentinel` (Helm 3 副本 Redis + 3 副本 Sentinel `StatefulSet`)。可选 `NetworkPolicy` (限制入站流量并放行 DNS 出站) 同时支持 `k8s-single` 与 `k8s-sentinel`; 双 `PodDisruptionBudget` (`minAvailable: 2`, 分别保护 Redis 与 Sentinel) 仅适用于 `k8s-sentinel`。
- **四种持久化模式**: 支持 `memory-only` (纯内存缓存, 默认)、`rdb` (定时快照)、`aof` (纯 AOF, `appendfsync everysec` 与 RDB 前导) 及 `hybrid` (RDB + AOF 混合持久化)。淘汰策略默认随持久化模式自动对齐 (`memory-only` 或 `cache` 负载用 `allkeys-lru`, 持久化非缓存用 `noeviction`), 显式错配时输出告警。
- **确定性硬件与四层内核参数推导**: 依硬件规格与持久化模式推算 `maxmemory` 并按精确字节数落盘 (1 MiB 向下对齐; 持久化模式预留 30% 至 40% 内存吸收 `BGSAVE` / AOF rewrite 写时复制 COW 峰值, 纯内存取 75% 至 80%), 4 核及以上按留核规则 (`clamp(floor(cpuCores * 0.75), 2, min(8, floor(cpuCores) - 1))`) 启用 `io-threads` 与 `io-threads-do-reads`, `>= 2C` 启用 `lazyfree` 与 `jemalloc-bg-thread`, `>= 2C && >= 2G` 启用 `activedefrag` (单核或低内存自动关闭防延迟毛刺); Redis K8s `StatefulSet` 设为 `requests == limits` 以满足 Guaranteed QoS; 同步推导 `maxclients`、`tcp-backlog`、`ulimit nofile` (上限 `262144`) 及对齐的 Linux VM 与 PVE 宿主机参考内核参数 (`sysctl`: `somaxconn`、`tcp_max_syn_backlog`、`file-max`、`nf_conntrack_max`、`vm.overcommit_memory=1`、`vm.swappiness=1`)。
- **官方镜像、零明文配置与 Redis 8 ACL v2**: 直接使用官方 `redis:8.12.1` 镜像 (支持自定义镜像名、标签及 `@sha256:` 摘要钉死), 零定制容器镜像构建; 默认禁用匿名账号 (`user default off`) 以替代已弃用的 `rename-command`, 内置最小权限系统角色 (`admin`、`probe`、`backup`, 哨兵模式补 `repl`、`sentinel`) 及业务应用账号 (支持可选 `keyPrefix` 键与频道命名空间隔离、`readOnly` 只读模式、声明式跨应用只读订阅频道 `subscribeChannels` 选择器 `(+subscribe +unsubscribe &<channel>)`, 统一剔除 `-@dangerous -@admin`, 同步覆盖 Redis 8 扩展模块命令分类); Podman 容器通过 `env_file: [./.env.secrets]` (`0600`) 注入运行时口令并在 `/run/redd/` 动态渲染 ACL/探活/复制凭据, 经 `gosu` / `su-exec` 降权至 `UID 999` (`redis`) 接管 PID 1, 容器日志统一采用 `json-file` 驱动并按磁盘规格限制单文件大小 (`50m` / `100m`)。
- **12 位指纹隔离与无敏伴生锁**: 自动生成 12 位十六进制实例指纹并嵌入目录、容器名、卷、网络、备份路径、Helm Release、macOS LaunchAgent `.plist` 与 Windows 计划任务 (`ReddRedisBackup-<指纹>`), 消除同机多实例命名冲突。Windows 目标节点 (`nodes[].os: 'windows'`) 额外产出原生 PowerShell 运维脚本 `redd.ps1` (UTF-8 BOM + CRLF, 兼容 PowerShell 5.1 / 7+ 及 Podman Desktop / Docker Desktop, 内置 `icacls` SID 权限收紧、stdin 驱动的 `acl-reload`/`add-app`/`apply-secrets` 与 .NET `GZipStream` 备份恢复) 及免策略报错入口 `redd.cmd`; `<stem>.lock.json` 与全局 XDG 索引写盘全程受硬链排他写锁 (含死锁与超时空锁 `.reclaim` 回收)、祖先链符号链接守卫及暂存目录原子切换与失败回滚保护。

## Bun 与 Node.js 运行要求

- **双运行时**: 原生兼容 Bun 与 Node.js (`>= 22.18.0`, 与 `package.json` 中的 `engines.node` 一致), 均可直接导入 ESM 模块。
- **零第三方运行时依赖**: 仅依赖运行时内置 `node:` 标准库 (`sideEffects: false`)。
- **类型与模板随包附带**: 随包提供完整 TypeScript 类型声明 (`dist/index.d.ts`) 与参数化模板资产 (`assets/template/`), 无需额外拉取外部模板。

## 安装

```shell
npm install @iyowei/redd
bun add @iyowei/redd
```

## TypeScript 快速开始: 校验、推导与预览装配

结合 `validateManifest`、`computeSizing` 与 `generateBundle` 完成清单校验、公式推导与不落盘预览 (`dryRun: true`):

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
    { name: 'app', user: 'appuser', keyPrefix: 'app:' },
    { name: 'report', user: 'reportro', keyPrefix: 'app:', readOnly: true },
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

// 1. 严格清单校验 (拦截未知字段、路径穿越、注入字符与保留 ACL 账号冲突)
const warnings = validateManifest(manifest, 'zh');

// 2. 确定性硬件与四层内核参数推导
const sizing = computeSizing(hardware, {
  persistence: 'aof',
  locale: 'zh',
});
console.log(sizing.formulaSummary, warnings);

// 3. 预览装配结果 (dryRun: true 不加锁、不写盘; 移除后落盘至 dist/ 与无敏伴生锁)
const result = generateBundle({
  workDir: process.cwd(),
  manifest,
  manifestPath: './redis-shared.json',
  dryRun: true,
  locale: 'zh',
});

console.log('实例指纹:', result.fingerprint);
console.log('无敏伴生锁:', result.lockFile);
console.log('maxmemory (MiB):', result.sizing.maxmemoryMb);
console.log('备份隔离路径:', result.backupDirs);
```

## 可编程 API 一览

| 导出符号                                                                                                                       | 用途                                                                                                                                                                                                  |
| ------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `generateBundle(options?)`                                                                                                     | 主编排入口: 校验清单、推导公式、在排他写锁与符号链接守卫内经暂存目录原子提交无敏伴生锁 `<stem>.lock.json` 并登记全局 XDG 索引, 按 `locale?: ReddLocale` 渲染双语 Podman 或 Helm 包并返回一次性凭据    |
| `validateManifest(manifest, locale?)`                                                                                          | 严格白名单与 DNS-1123 清单校验器 (拦截手写 `fingerprint` / `overrides`、未知字段、路径穿越、受保护系统目录、Shell 元字符及保留 ACL 账号冲突; 明文口令告警; 支持 `@sha256:` 镜像摘要钉死)              |
| `computeSizing(hw, options?)`                                                                                                  | 确定性硬件与四层内核公式引擎 (按 `persistence` / `maxmemoryPolicy` / `locale` 推导 `maxmemory`、留核 `io-threads`、后台维护开关、`maxclients`、`tcp-backlog`、`ulimit nofile` 及 VM / PVE 内核参考值) |
| `recommendSafePort(rng?)` / `digitalRoot(n, locale?)`                                                                          | 随机推荐数根为 `3 / 6 / 9` 的 5 位安全监听端口 (`10002-29997`), 自动排除 `16379` / `26379`、K8s NodePort 与系统临时端口区间                                                                           |
| `renderTemplate(name, raw, vars, locale?)`                                                                                     | 严格 `{{UPPER_SNAKE}}` 模板渲染器: 渲染前按 `locale` 裁剪 `{{#zh}}` / `{{#en}}` 双语块, 放行 `{{.Field}}` 表达式, 缺参或残留花括号即抛 `TemplateRenderError`                                          |
| `parseSshInput(raw, field?, locale?)` / `deriveRemoteHome(...)` / `resolveServerBackupDir(...)` / `resolveServerStackDir(...)` | SSH 连接串净化提取器 (拒绝 Shell 元字符及 `-F` / `-J`) 与同机多实例幂等远程路径计算工具 (含服务前缀去重)                                                                                              |
| `readInstanceLock(...)` / `writeInstanceLock(...)` / `deriveCompanionLockPath(...)` / `withStateLock(...)`                     | Schema v2 无敏伴生锁与 `--global-only` 锁原语 (`deriveGlobalOnlyLockPath`、`assertSafeStateDir`、`assertSafeStateFile`、`writeSecretFile`)                                                            |
| `resolveTemplateRoot(...)` / `resolveTemplateFilePath(...)` / `readTemplateFile(...)` / `copyTemplateFile(...)`                | 模板资产定位与安全拷贝 (优先级 `overrideDir` > `REDD_TEMPLATE_DIR` > `assets/template/` > `template/`, 自动还原 `env.tmpl`、`env.secrets.tmpl` 与 `_helmignore` 无点载体名)                           |
| `ConfigError` / `SizingError` / `TemplateRenderError`                                                                          | 结构化领域错误类型                                                                                                                                                                                    |

其余细粒度校验函数、正则常量、包信息辅助与完整类型 (`validateAppInput`、`validateNodeBindIp`、`validateSafeAbsPath`、`SAFE_ABS_PATH_RE`、`SAFE_WIN_ABS_PATH_RE`、`RESERVED_ACL_USERS`、`HARDWARE_BOUNDS`、`ASSET_CARRIERS`、`InstanceLock`、`EphemeralCredentials`、`randomFingerprint`、`randomAlnumSecret`、`resolvePackageRoot`、`readPackageVersion`、`ReddLocale`、`DeployManifest`、`ComputedSizing` 等) 同样从根入口导出, 完整签名以随包 `dist/index.d.ts` 为准。

## 内置模板资产 (Podman / Helm / Schema)

发行包在 `assets/template/` (源码态对应仓内 [`packages/redd/template/`](https://github.com/iyowei/clis/tree/main/packages/redd/template)) 中附带全套参数化模板资产, 构建期由 `scripts/build-assets.ts` 生成 `assets/manifest.json` 供运行时校验模板锚点。

### 资产布局与点号载体还原

依据随包构建清单 `assets/manifest.json`, 内置 33 个模板文件按目标交付形态分为三组:

| 资产目录  | 文件数 | 涵盖模板与产物用途                                                                                                                                                                                                                                                                                                                                             |
| --------- | ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `podman/` | `13`   | Podman / Docker 单机与哨兵拓扑模板: `podman-compose.yml.tmpl`、`redis.conf.tmpl`、`sentinel.conf.tmpl`、`env.tmpl`、`env.secrets.tmpl`、`Makefile.tmpl`、`tune-linux-host.sh.tmpl`、`backup.sh.tmpl`、`restore.sh.tmpl`、`bench.sh.tmpl`、macOS 定时备份 `redis-backup.plist.tmpl` 与 Windows 原生运维 `redd.ps1.tmpl`、`redd.cmd.tmpl`                        |
| `helm/`   | `18`   | Kubernetes 自包含 Helm Chart 与脚本模板: `Chart.yaml`、`_helmignore`、`values.yaml`、`values.generated.yaml.tmpl`、`create-secret.sh.tmpl`、`patch-secret-apps.sh.tmpl`、`deploy.sh.tmpl`, 以及 `templates/` 下的 Redis / Sentinel `StatefulSet`、各类 `Service`、`ConfigMap`、`Secret`、`PodDisruptionBudget`、`NetworkPolicy`、`_helpers.tpl` 与 `NOTES.txt` |
| `schema/` | `2`    | 输入清单 JSON Schema 校验定义 (`deploy.schema.json`) 与 1C2G 起步参考示例 (`redis-1c2g.example.json`)                                                                                                                                                                                                                                                          |

为避免 npm、yarn、pnpm 或 bun 在打包与解包时静默剔除点号隐藏文件, 构建期按单源映射 `ASSET_CARRIERS` 将 `.env.tmpl` 转为 `env.tmpl`、`.env.secrets.tmpl` 转为 `env.secrets.tmpl`、`.helmignore` 转为 `_helmignore`; 运行时经 `resolveTemplateFilePath`、`readTemplateFile` 与 `copyTemplateFile` 读取或拷贝时自动优先命中无点载体名并还原原名, 同时拦截路径穿越、绝对路径、盘符前缀、NUL 字节与目标路径符号链接。

### 路径覆盖环境变量 (REDD_TEMPLATE_DIR)

- `REDD_TEMPLATE_DIR`: 自定义模板根目录 (支持绝对或相对路径)。当调用方未显式传入 `generateBundle({ templateDir })` 或 `resolveTemplateRoot(overrideDir)` 时, 按 `overrideDir` > `REDD_TEMPLATE_DIR` > `assets/template/` > `template/` 优先级覆盖内置模板根目录。

## 设计文档与伴生 CLI 导航

- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [redd 产品文档与包级 ADR (0038-0040)](https://github.com/iyowei/clis/blob/main/packages/redd/docs/README.md)
- [生成器、输入清单与科学公式详解](https://github.com/iyowei/clis/blob/main/packages/redd/docs/designs/generator-and-formulas.md)
- [无敏伴生状态与凭据物理拆分决策 (ADR 0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [伴生命令行包 (`@iyowei/redd-cli`)](https://github.com/iyowei/clis/blob/main/packages/redd-cli/README.zh-CN.md)

## 仓库开发指南

环境准备、工作区脚本、双运行时验证与提交钩子, 见 [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)。

## 许可协议

MIT

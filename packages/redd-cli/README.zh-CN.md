# @iyowei/redd-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/redd-cli)](https://www.npmjs.com/package/@iyowei/redd-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/redd-cli)](https://www.npmjs.com/package/@iyowei/redd-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fredd-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/redd-cli/README.md) | **中文**

模板化 Redis 8 高性能部署装配 CLI (`redd`), 面向 Podman / Docker (Linux / macOS / Windows) 与 Kubernetes (Helm): 根据服务器 CPU、内存、磁盘与负载特征确定性推导 `maxmemory`、留核 `io-threads`、连接上限、四层内核调优参数与 Redis 8 原生 ACL v2, 采用本地零明文伴生锁与 `.env`/`.env.secrets` 物理拆分, 一键导出自包含、100% 零命名冲突的上线部署包。

本包是纯编程 API 与模板资产主包 [`@iyowei/redd`](https://www.npmjs.com/package/@iyowei/redd) 的命令行薄壳 (参数解析、4 步交互式配置向导与终端排版 UI)。如需在脚本或自动化流水线中以 TypeScript / JavaScript 编程调用, 请直接使用 `@iyowei/redd`。

## 设计理念: 声明式源码 + 领域编译器

手工维护生产 Redis 往往意味着散落一地的手改 `redis.conf`、已弃用的 `rename-command` 补丁、各层脱节的内核 `sysctl` 参数以及版本漂移的备份脚本。`redd` 用编译器范式收敛 Redis 部署与运维:

- **可入库的声明式源码 + 无敏伴生锁**: `infra` / 运维目录里只维护一份服务优先命名的紧凑 JSON 清单 (`redis-<name>.json`, 默认标识名 `shared`) 及其一对一无敏伴生锁 (`redis-<name>.lock.json`), 两者绝不落盘任何明文口令, 可直接提交 Git (`dist/` 与 `.env.secrets` 忽略); 校验器直接拒绝手写 `overrides` 与 `fingerprint`。
- **开发机零明文 + 运行时凭据物理拆分**: Podman / Docker 严格拆分纯无敏 `.env` (每次重新编译可安全覆盖) 与 `0600` `.env.secrets` (**仅**首次建库或 `--new-fingerprint` 产出, 服务器长期持有)。`users.acl.tmpl`、`redis.conf`、`sentinel.conf.init` 均不含静态密码, 容器启动与宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` 经 stdin 渲染 `/run/redd/users.acl`、`/run/redd/repl-auth.conf` 与 `/run/redd/probe.pass`; 新口令仅在终端一次性凭据卡片 (及 `--json` `ephemeralCredentials`) 输出, 二次更新、增量加应用与 `--rotate`/`--rotate-all` 产出的 `dist/` 均 100% 零明文、绝不覆盖线上口令。
- **Redis 8 领域编译器**: `redd` 将声明式清单确定性地编译为面向 Podman / Docker (Linux / macOS / Windows) 或 Kubernetes (Helm) 的完整自包含运行套件, 把内存/线程公式、四层内核对齐、ACL v2 加固与运维脚本全部收进编译器:

| 你只需要声明                                                                                         | 编译器替你兜底 (`redd`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ---------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hardware` (`cpuCores`、`memoryGb`、`diskGb`、`workload`、`expectedAppConnections`) 与 `persistence` | 确定性推导精确字节 `maxmemory` (纯内存 `75%-80%`; 持久化 `60%-70%` 预留 `30%-40%` fork COW 余量)、自动对齐 `maxmemory-policy` (`allkeys-lru` / `noeviction`)、4 核起按留核法则开启 `io-threads` (`<= min(8, floor(cpu)-1)`)、按核/内存启用 `lazyfree`/`jemalloc-bg-thread`/`activedefrag`、联动 `maxclients`/`tcp-backlog`/`nofile` 与 K8s Guaranteed QoS (`requests == limits`)。                                                                                                                                                                                                                             |
| `nodes[].os` (`linux` / `macos` / `windows`)                                                         | 产出 `tune-linux-host.sh` 写入带指纹的 Linux VM `sysctl` (`somaxconn >= 2 x tcp-backlog`、`file-max >= 4 x nofile`、`nf_conntrack_max`、`vm.overcommit_memory=1`、`vm.swappiness=1`)、`limits.d` `nofile`、禁用透明大页 THP (`never`) 并输出对齐的 PVE 宿主机参考参数; Windows 节点原生生成 `redd.ps1` + `redd.cmd` (兼容 PowerShell 5.1/7+ 与 Podman/Docker Desktop 自动回退、`icacls` SID 权限收紧、stdin 驱动的 `acl-reload`/`add-app`/`apply-secrets` 与每日计划任务)。                                                                                                                                    |
| `name`、`stackPrefix`、`backupDir`                                                                   | 在 `<stem>.lock.json` 锁存 12 位十六进制唯一实例指纹并自动登记至全局无敏 XDG 索引 (`redd ls` 全局盘点与跨 `redd`/`codd` 宿主机+端口 / `sentinelPort` 冲突预警), 嵌入产物目录、容器/哨兵名、数据卷、网络、备份路径、`sysctl.d`/`limits.d`、Helm Release、macOS `.plist` 与 Windows 计划任务 (`ReddRedisBackup-<指纹>`), 实现同机多实例零命名冲突。                                                                                                                                                                                                                                                              |
| `apps: [{ name, user, keyPrefix?, readOnly? }]`、`port`、`bindIp`                                    | 直用官方 `redis:8.12.1` 镜像 (支持 `@sha256:` 摘要钉死, 零定制镜像), 输出零明文 `redis.conf`、`sentinel.conf.init` 与 `users.acl.tmpl` (`user default off`, 拆分 `admin`/仅 `+ping` 的 `probe`/`backup`/`repl`/`sentinel` 与按 `keyPrefix`/`readOnly` 隔离且禁用 `-@dangerous -@admin` 的业务账号), 运行时由 `0600` `.env.secrets` 在 `/run/redd/` 注入并经 `gosu`/`su-exec` 降权至 UID `999` (`redis`) 接管 PID 1 (K8s 非 root `999:999` + `RuntimeDefault` seccomp + `drop ALL`、`minAvailable: 2` PDB 与可选 NetworkPolicy), 默认绑定 `127.0.0.1` 与安全端口 `6479`, 落盘受祖先链软链守卫与硬链排他锁保护。 |
| 可选保留与配额 (`keepDaily`、`keepWeekly`、`backupMinFreeMb`、`backupMaxTotalMb`)                    | 随包提供 `backup.sh` (`BGSAVE SCHEDULE` + `LASTSAVE` 确定性轮询、剩余空间底线与总量预警、RDB + AOF 日/周轮转与隔离 `--drill` 演练)、`restore.sh` (RDB 魔数与 tar 路径穿越校验、离线 RDB 转 AOF `appendonlydir`) 与 `bench.sh` (临时 `__redd_bench__:*` 最小权限 ACL 压测并退出自动回收), Windows 端由 `redd.ps1` 原生 `.NET GZipStream` 对等实现。                                                                                                                                                                                                                                                             |

- **部署套件随编译器持续演进**: 当 `redd` 迭代出更严谨的 ACL 规则、内核对齐参数或备份恢复脚本时, 升级 CLI (`redd update`) 后用同一份清单重新编译并同步, 即可让存量实例平滑吃上最新最佳实践, 无需手工维护散落各机的运维脚本。
- **与业务仓库的清晰边界**: 业务项目只消费 Redis 连接串, 共享缓存/数据声明与 `*.lock.json` 收口在 `infra` 仓库 (同目录可与 `mongodb-*.json` 自然并存), 并通过全局 XDG 索引支持任意目录 `redd ls` 检索与裸名重跑; 需要当前目录零落盘时传 `--global-only` 即可。

```text
redis-shared.json + redis-shared.lock.json (可入库声明式源码)
  -->  redd (领域编译器)
  -->  dist/redis-shared-<fp>/ (可随时重建的运行套件; 服务器长期持有 0600 .env.secrets)
```

## 运行要求

- **双运行时与装包差异**: 优先使用 Bun, 无 Bun 时回退 Node.js (`>= 22.18.0`, 对应本包 `engines.node`)。Homebrew、`install.sh` / `install.ps1` 一键脚本、仓内 `bin/redd` (`bin/redd.cmd`) 启动器与 `bunx @iyowei/redd-cli` 均可在纯 Bun 或纯 Node.js (`>= 22.18.0`) 环境下直接运行 (`bunx` 直接由 Bun 执行入口, 不经 OS shebang); 而 `npx` 以及 `npm install -g` / `bun install -g` 全局装包生成的入口指向 `bin/redd.mjs` (`#!/usr/bin/env node`), 需先拉起宿主 `node` (`engines.node >= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 环境请用「1. Homebrew」、「2. 一键脚本安装」、「3. 免安装体验 (`bunx`)」或「5. 本地源码运行」。
- **零第三方运行时依赖**: 仅依赖运行时内置 API, 全部参数化模板随包内建在 `assets/template/`。
- **跨平台安全启动器**: 支持 macOS、Linux 与 Windows; 内置 PATH 绝对化防当前目录劫持、独立 `bin/bunfig.toml` 隔离 (阻断工作目录配置与 `.env` 注入) 以及 `dist/manifest.json` SHA-256 产物自证 (`sourceFallback: false`, 仅认构建产物)。

## 安装

### 1. Homebrew (macOS / Linux 推荐)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并生成免 Node 启动入口:

```shell
brew install iyowei/tap/redd
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测本机 `bun` 或 `node >= 22.18.0`; 若均未安装, 默认下载校验后装入隔离私有 Bun (POSIX 位于 `~/.local/share/clis/runtime`, Windows 位于 `%LOCALAPPDATA%\clis`, 不污染全局环境) 并生成无需 Node 的 `redd` 启动入口。外网脚本分别通过仓内 [install.sh](https://github.com/iyowei/clis/blob/main/packages/redd-cli/install.sh) 与 [install.ps1](https://github.com/iyowei/clis/blob/main/packages/redd-cli/install.ps1) 转发至仓根主安装器; 无法直连海外网络时可在 POSIX 显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball` (PowerShell 对应 `-InstallerUrl` / `-BunUrl` / `-Registry` / `-FromTarball`), 或设环境变量 `REDD_INSTALLER_URL` / `REDD_BUN_URL` / `REDD_REGISTRY`。

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.sh \
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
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
# 默认官方源安装 (irm / iex 为 PowerShell 内置下载与执行别名)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.ps1 | iex

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
$env:REDD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:REDD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:REDD_REGISTRY = "https://registry.npmmirror.com"
irm https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/redd-cli/install.ps1 | iex
```

### 3. 免安装体验

```shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx @iyowei/redd-cli

# 使用 node (需宿主具备 node >= 22.18.0)
npx @iyowei/redd-cli
```

### 4. 全局安装 (npm / bun)

> **注意**: 通过 `npm install -g` 或 `bun install -g` 全局装包生成的入口指向 `bin/redd.mjs` (`#!/usr/bin/env node`), 需宿主 `PATH` 中有 `node` (`>= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun)。纯 Bun 无 Node 环境请使用「1. Homebrew」、「2. 一键脚本安装」、「3. 免安装体验 (`bunx`)」或「5. 本地源码运行」。

```shell
# 注意: npm / bun install -g 产生的全局入口依赖 node 引导 (bin/redd.mjs shebang)
npm install -g @iyowei/redd-cli
bun install -g @iyowei/redd-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build

# 直接运行本地启动器验证
./packages/redd-cli/bin/redd --help

# 可选: 软链到 ~/.local/bin 方便全局调用
chmod +x packages/redd-cli/bin/redd packages/redd-cli/bin/redd.mjs
ln -sf "$PWD/packages/redd-cli/bin/redd" ~/.local/bin/redd
```

也可在 shell 配置文件中设置化名:

```shell
alias redd="/path/to/clis/packages/redd-cli/bin/redd"
```

**Windows (PowerShell)**:

```powershell
# 在仓库根执行 bun install && bun run build 后, 把 packages\redd-cli\bin 加入用户 PATH (内含 redd.cmd 启动器)
$bin = "$env:USERPROFILE\tools\clis\packages\redd-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## 使用示例

```shell
# 打开 4 步交互式配置向导 (在当前目录保存 redis-<name>.json 与无敏伴生锁)
redd wizard

# 查看全局索引的全部实例、伴生锁指纹与跨工具端口冲突 (支持 --local 与 --json, 别名 ls)
redd list
redd list --local
redd ls --json

# 在当前目录导出 deploy.schema.json、redis-1c2g.example.json 与 Git 友好 .gitignore
redd init

# 要求当前目录零落盘时传 --global-only, 全部写入全局 XDG 数据目录
redd init --global-only
redd wizard --global-only

# 无参智能探测 (redis.json > 唯一 redis-*.json), 或显式传入路径 / 全局索引裸名
redd
redd redis-shared.json
redd -c redis-shared -o ./release-bundles

# 仅校验清单并预览硬件推导公式, 不写入任何磁盘文件
redd redis-shared.json --dry-run

# 以结构化 JSON 格式输出 (便于脚本与 AI Agent 集成)
redd redis-shared.json --json

# 仅轮换业务、备份与探活 ACL 账号密码 (实例指纹与 admin/repl/sentinel 保持不变, 一次性展示新口令)
redd redis-shared.json --rotate

# 轮换含 admin/repl/sentinel 在内的全部凭证 (仅限全新部署前使用)
redd redis-shared.json --rotate-all

# 生成全新的 12 位唯一实例指纹 (同台服务器并行部署新一套实例)
redd redis-shared.json --new-fingerprint

# 通过 -- 终止旗标解析, 读取以短横线开头的清单文件名
redd -- -staging.json

# 查看或固定界面显示语言 (system | en | zh)
redd lang zh
redd lang en

# 检查更新或预览卸载 (自动识别当前安装器)
redd update --check
redd uninstall --dry-run
```

## 命令与旗标参考

| 命令 / 旗标                      | 说明                                                                                                                                                                                                    |
| -------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `redd wizard` / `-i`, `--wizard` | 启动 4 步交互式配置向导 (默认在当前目录保存服务优先 `redis-<name>.json` 与无敏伴生锁, 同名冲突支持原地更新或 4 级语义推导新建; 传 `--global-only` 时写入全局 XDG 目录)                                  |
| `redd init` / `--init-schema`    | 在当前目录导出 `deploy.schema.json`、`redis-1c2g.example.json` 与仅忽略 `dist/` 和 `.env.secrets` 的 `.gitignore` (传 `--global-only` 时写入全局 XDG 数据目录)                                          |
| `redd list` / `redd ls`          | 只读盘点全局 XDG 索引中全部实例、伴生锁指纹、缺失文件状态及跨工具端口冲突 (加 `--local` 仅查当前目录, 支持 `--json`, 零明文口令)                                                                        |
| `redd lang [system\|en\|zh]`     | 查看或独立保存显示语言偏好 (`~/.config/redd/lang.json` / `%APPDATA%\redd\lang.json`, 默认 `system`)                                                                                                     |
| `redd update`                    | 自动识别当前安装器升级到最新版, 源码软链态自动卸载并转全局重装 (`--check` / `--pm` / `--registry` / `--force` / `--verbose` / `--json`)                                                                 |
| `redd uninstall`                 | 彻底卸载 CLI 与默认配置目录 (`--dry-run` / `--keep-config` / `-y`, `--yes` / `--pm` / `--verbose` / `--json`; 保留全局 XDG 数据目录)                                                                    |
| `redd [配置文件.json]`           | 按指定清单编译部署包 (无参时按 `redis.json` > 唯一 `redis-*.json` 智能探测; 显式传入裸名优先查当前目录, 未命中时自动回查全局 XDG 索引)                                                                  |
| `-c`, `--config <路径>`          | 显式指定 JSON 清单文件路径或全局索引裸名 (与位置参数互斥)                                                                                                                                               |
| `-o`, `--out <目录>`             | 指定部署安装包的导出目录 (默认 `<清单目录>/dist`, `--global-only` 默认全局数据目录下 `dist/`; 相对 `-o` 按当前目录解析)                                                                                 |
| `--local`                        | 仅在 `redd ls` / `redd list` 下生效, 限制只扫描当前目录清单与伴生锁 (与 `--global-only` 互斥)                                                                                                           |
| `--global-only`                  | 零当前目录落盘模式: 将无敏锁落盘于全局 XDG 状态目录 (`~/.local/state/redd/instances/`), 编译后的 `dist/` 存入全局 XDG 数据目录 (`~/.local/share/redd/dist/` / `REDD_HOME`)                              |
| `--rotate`                       | 仅轮换业务应用、备份与探活 ACL 账号密码 (实例指纹与 `admin`/`repl`/`sentinel` 密码保持不变, 本次一次性展示新口令)                                                                                       |
| `--rotate-all`                   | 轮换包含 `admin`、`repl`、`sentinel` 在内的全部凭证 (仅限全新部署前使用, 本次一次性展示新凭据)                                                                                                          |
| `--bootstrap`                    | 保留当前指纹并重出首次凭据与 `.env.secrets` / `create-secret.sh` (仅限尚未首次部署的实例; 与 `--rotate*` 互斥)                                                                                          |
| `--new-fingerprint`              | 生成全新的 12 位十六进制实例唯一指纹 (同机并行部署新实例时使用)                                                                                                                                         |
| `--dry-run`                      | 仅校验清单并预览硬件推导公式, 不写入任何磁盘文件、绝不输出 `ephemeralCredentials` (向导模式下亦跳过保存清单)                                                                                            |
| `--json`                         | 以结构化 JSON 格式输出至 `stdout` (覆盖 `--help` / `--version` / `init` / `list` / `lang` / `update` / `uninstall` / `--dry-run` 与部署包生成, 新凭据仅经 `ephemeralCredentials` 输出; 错误至 `stderr`) |
| `--lang <system\|en\|zh>`        | 单次覆盖当前执行的界面语言 (另支持环境变量 `REDD_LANG` / `CLIS_LANG`)                                                                                                                                   |
| `--`                             | 终止旗标解析, 其后参数均按位置清单路径处理                                                                                                                                                              |
| `-V`, `-v`, `--version`          | 打印当前 `@iyowei/redd-cli` 版本号                                                                                                                                                                      |
| `-h`, `--help`                   | 打印帮助说明                                                                                                                                                                                            |

## 退出码

- `0`: 成功完成 (含 `--help`、`--version`、`init`、`list`、`--dry-run`、`lang`、`update`、`uninstall` 及正常生成部署包)。
- `1`: 任一错误 (参数解析错误、清单校验拦截、无参多候选冲突 `AMBIGUOUS_MANIFEST`、`wizard --json` 拒行、`update`/`uninstall` 失败、伴生锁损坏、模板缺失或磁盘读写失败)。
- `130`: 交互式向导被用户取消 (`Ctrl+C` 或标准输入流提前关闭)。

## 环境变量

- `REDD_STATE_HOME` / `REDD_HOME`: 自定义全局 XDG 状态目录 (保存全局 `index.json` 与 `--global-only` 锁; 优先级 `REDD_STATE_HOME` > `REDD_HOME/state` > POSIX `$XDG_STATE_HOME/redd` 或 `~/.local/state/redd`, Windows `%LOCALAPPDATA%\redd\state`) 与全局 XDG 数据目录 (保存 `--global-only` `dist/` 产物与 `init --global-only` 模板; `REDD_HOME` > POSIX `$XDG_DATA_HOME/redd` 或 `~/.local/share/redd`, Windows `%LOCALAPPDATA%\redd`)。与 `~/.config/redd/` 配置目录物理隔离, 确保 `redd uninstall` 不会误删索引与产物。
- `REDD_LANG` / `CLIS_LANG`: 覆盖显示语言偏好 (`system` / `en` / `zh`, 优先级低于 `--lang`, 高于 `~/.config/redd/lang.json` 与操作系统语言)。
- `REDD_THEME` / `COLORFGBG`: `REDD_THEME` 显式设为 `light` 或 `dark` 切换浅色/深色终端配色主题; 未设置时自动读取 `COLORFGBG` 判断终端背景明暗, 均不可用时默认深色。
- `NO_COLOR` / `TERM=dumb`: 非空 `NO_COLOR` 禁用终端 ANSI 颜色转义 (`stdout` 与 `stderr` 同时各自独立判定 `isTTY`, 重定向至非 TTY 流时严格降级为纯文本); `TERM=dumb` 除关闭终端配色外, 还会关闭光标控制与原始按键会话, 使交互式向导自动降级为纯文本行读取的编号提示模式。
- `REDD_TEMPLATE_DIR`: 覆盖内置 `assets/template/` 模板根目录的自定义路径 (优先级低于编程 API 的 `templateDir` 选项, 高于包内置资产)。
- `REDD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `redd update` 在未传 `--registry` 时按优先级采用的 npm 注册表地址。

## 生成产物与凭据生命周期

- **`<清单目录>/<stem>.lock.json` (可入库无敏伴生锁, `0644`)**: 与清单文件严格一对一锚定 (`redis-shared.json` -> `redis-shared.lock.json`), 仅记录 12 位 `fingerprint`、目标宿主机/端口摘要、系统 ACL 用户名与 `provisionedApps` 列表; 本机与仓库绝不持久保存任何明文口令。
- **`~/.local/state/redd/index.json` (全局无敏 XDG 状态索引)**: 每次正式编译自动登记, 支撑跨目录 `redd ls` 全局盘点、裸名查找与跨 `redd`/`codd` 宿主机+端口 / `sentinelPort` 冲突预警。需要当前目录零落盘时传 `--global-only`, 锁落盘于 `<stateDir>/instances/<fp>.lock.json`, `dist/` 写入全局数据目录 (`~/.local/share/redd/dist/` / `REDD_HOME`)。
- **`<清单目录>/dist/` (可随时重建的运行包)**: 经临时暂存目录原子切换落盘, 剔除源码与文档冗余:
  - **Podman / Docker 单机 (`single`)**: `<清单目录>/dist/<前缀>-<实例名>-<指纹>/`, 内含纯无敏 `.env`、零明文 `redis.conf` 与 `users.acl.tmpl`、`podman-compose.yml`, 以及 `.env.secrets` (`0600`, **仅**首次建库、`--bootstrap` 或 `--new-fingerprint` 产出, 线上由服务器长期持有; 二次更新、增量加应用与 `--rotate`/`--rotate-all` 均不再产出 `.env.secrets`); Linux / macOS 节点附带 `Makefile` (`check-env`、`add-app`、`apply-secrets`、`acl-reload`、`tune-host`、`up`)、`tune-linux-host.sh`、`backup.sh`、`restore.sh`、`bench.sh` (`0755`) 及 macOS `com.redd.redis-backup-<指纹>.plist`; Windows 节点附带原生 `redd.ps1` 与 `redd.cmd` (`.\redd.cmd up && .\redd.cmd status`、`acl-reload`、`add-app`、`apply-secrets`)。
  - **Podman 哨兵高可用 (`sentinel`)**: `<清单目录>/dist/<前缀>-<实例名>-<指纹>-<节点名>/` 共 3 个独立物理节点目录 (默认 `node1` 至 `node3`), 共用指纹, 均含零明文 `redis.conf`、`users.acl.tmpl` 与 `sentinel.conf.init`, 以及 `.env.secrets` (`0600`, 仅首次建库 / `--new-fingerprint` 产出)。
  - **Kubernetes Helm (`k8s-single` / `k8s-sentinel`)**: `<清单目录>/dist/<release>[-<指纹>]-k8s/`, 内含便携无密钥 `chart/`、零明文 `values.generated.yaml`、`deploy.sh` (`0700`, 绝不误覆写既有 Secret)、`create-secret.sh` (`0700`, **仅**首次且未配置 `existingSecret` 时产出) 以及增量加应用时的零明文 `patch-secret-apps.sh` (`0700`)。
- **一次性凭据交付**: 仅在首次建库、增量新增业务账号、`--rotate` 或 `--rotate-all` 真正产生新口令时, 在终端输出一次性凭据卡片 (及 `--json` `ephemeralCredentials`); 二次无敏更新与 `--dry-run` 严格不输出任何凭据。
- **Windows NTFS 权限提示**: 在 Windows 环境下写出 `.env.secrets` 或 `create-secret.sh` 等敏感凭证文件时, POSIX `0600` 权限位不会在 NTFS 上强制生效 (`redd` 会输出明确告警); 请使用 Windows 自带的 `icacls` (NTFS 访问控制列表命令行工具) 核查目录与文件 ACL, 确保仅限当前用户访问。

## 遵循的标准与最佳实践

`redd` 遵循以下六项 CLI 规范:

- **AI Agent 友好与确定性执行**: 禁止在清单手写 `overrides` 与 `fingerprint`, 内存上限、I/O 线程、连接上限与四层内核参数均由硬件公式确定性算出; 本地伴生锁零明文且可安全入库; 支持清单驱动的非交互生成、`--dry-run` 落盘前校验、结构化 `--json` 输出与错误载荷 (含 `AMBIGUOUS_MANIFEST`), 退出码明确, 也可直接调用 `@iyowei/redd` 可编程 API。
- **[clig.dev](https://clig.dev)**: `stdout` 与 `stderr` 分流, 面向人类的 4 步交互向导兼顾非 TTY / `TERM=dumb` / `--dry-run` 自动化安全, 提供完整 `--help` 与即时输入校验反馈。
- **POSIX & GNU 规范**: 标准 `-h` / `--help`、`-V` / `-v` / `--version`、通过 `--` 终止选项解析 (如 `redd -- -staging.json`) 以及清晰退出码 (`0` / `1` / `130`)。
- **[`NO_COLOR`](https://no-color.org)**: 尊重非空 `NO_COLOR`、`TERM=dumb` 与 `stdout`/`stderr` 各自 `isTTY` 自动去色降级。
- **XDG Base Directory**: 语言偏好存于 `$XDG_CONFIG_HOME/redd/lang.json` (`~/.config/redd/lang.json` / `%APPDATA%\redd\lang.json`), 全局无敏索引与 `--global-only` 锁存于 `$XDG_STATE_HOME/redd` (`~/.local/state/redd` / `%LOCALAPPDATA%\redd\state`), `--global-only` 产物存于 `$XDG_DATA_HOME/redd` (`~/.local/share/redd` / `%LOCALAPPDATA%\redd`), 独立运行时隔离于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 基于 [`@iyowei/redd`](https://github.com/iyowei/clis/tree/main/packages/redd#readme) API 主包构建 CLI 薄壳, 默认静默简洁, 明确的配置优先级 (`--lang` > `REDD_LANG` > `CLIS_LANG` > `lang.json` > 系统语言)。

## 开发指南

环境准备、常用命令、双运行时验证与提交钩子, 见 [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)。

## 文档导航

- [CLI 命令面与交互契约](https://github.com/iyowei/clis/blob/main/packages/redd-cli/docs/designs/cli-surface.md)
- [无敏伴生状态与凭据物理拆分决策 (ADR 0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [redd-cli 包内文档入口](https://github.com/iyowei/clis/blob/main/packages/redd-cli/docs/README.md)
- [redd 产品文档与 ADR 入口](https://github.com/iyowei/clis/blob/main/packages/redd/docs/README.md)
- [生成器、输入清单与科学计算公式详解](https://github.com/iyowei/clis/blob/main/packages/redd/docs/designs/generator-and-formulas.md)
- [可编程 API 包 (`@iyowei/redd`)](https://github.com/iyowei/clis/blob/main/packages/redd/README.zh-CN.md)
- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT

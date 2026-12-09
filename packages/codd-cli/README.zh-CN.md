# @iyowei/codd-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/codd-cli)](https://www.npmjs.com/package/@iyowei/codd-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fcodd-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/codd-cli/README.md) | **中文**

模板化 MongoDB 9.0 高性能部署装配 CLI (`codd`), 面向 Podman (Linux / macOS) 与 Kubernetes (Helm): 根据服务器 CPU、内存、硬盘与读写特征确定性推导缓存、连接数、oplog、全链路压缩与句柄上限, 采用本地零明文伴生锁与 `.env`/`.env.secrets` 物理拆分, 一键导出干净、自包含且 100% 零命名冲突的上线部署包。

本包是纯编程 API 包 [`@iyowei/codd`](https://www.npmjs.com/package/@iyowei/codd) 的命令行薄壳 (参数解析、4 步交互式向导与终端排版 UI)。如需在脚本或自动化流水线中以 TypeScript/JavaScript 编程调用, 请直接使用 `@iyowei/codd`。

## 设计理念: 声明式源码 + 领域编译器

手工维护生产 MongoDB 往往意味着在多台服务器间拷贝 `podman-compose.yml`、`mongod.conf`、内核调优与备份脚本, 时间一长配置漂移且难以复现。`codd` 用编译器的方式收敛数据库运维:

- **可入库的声明式源码 + 无敏伴生锁**: `infra` / 运维目录里只维护一份服务优先命名的紧凑 JSON 清单 (`mongodb-<name>.json`, 默认标识名 `shared`) 及其一对一无敏伴生锁 (`mongodb-<name>.lock.json`), 两者均绝不落盘任何密码或 `keyFile`, 可直接提交 Git (`dist/` 与 `.env.secrets` 忽略); 校验器拒绝手写 `overrides` 与 `fingerprint`, 避免零散魔改破坏确定性。
- **开发机零明文 + 运行时凭据物理拆分**: Podman 严格拆分纯无敏 `.env` (每次重新编译可安全覆盖) 与 `0600` `.env.secrets` (**仅**首次建库或 `--new-fingerprint` 产出, 部署后由服务器长期持有); 新凭据仅在终端一次性凭据卡片 (及 `--json` `ephemeralCredentials`) 输出, 二次无敏更新、增量加库与 `--rotate`/`--rotate-all` 产出的 `dist/` 均 100% 零明文、绝不覆盖线上口令。增量新增业务库或轮换口令时在服务器侧通过 stdin 执行 `make add-extra-app` / `make apply-secrets` 原地原子更新。
- **MongoDB 9.0 领域编译器**: `codd` 将声明式清单确定性地编译为面向 Podman (`single` / `replica-set`) 或 Kubernetes (`k8s-single` / `k8s-rs`) 的完整自包含运行套件, 把公式推导、宿主机调优与运维防线全部收进编译器:

| 你只需要声明                                                                        | 编译器替你兜底 (`codd`)                                                                                                                                                                                                                                                                                                                                             |
| ----------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `hardware` (`cpuCores`、`memoryGb`、`diskGb`、`workload`、`expectedAppConnections`) | 确定性推导 WiredTiger 缓存 (`0.45-0.55 x (RAM - 1)`)、非缓存安全连接上限、`oplogSizeMB`、块压缩 (`zstd` / `snappy`)、`nofile` 句柄上限 (`>= 65536`, 省略 `nproc` 兼容 rootless Podman)、优雅停机窗口与 K8s `requests.memory == limits.memory`。                                                                                                                     |
| `nodes[].os` (`linux` / `macos`)                                                    | 产出 `tune-linux-host.sh` (`make tune-host` / `make check-perf`) 持久化 MongoDB 9.0 per-CPU TCMalloc 透明大页 (`always` / `defer+madvise` / `max_ptes_none=0`)、`vm.swappiness=1`、`vm.overcommit_memory=1`、`vm.max_map_count >= 262144` 与 `GLIBC_TUNABLES=glibc.pthread.rseq=0`, 支持 macOS Podman VM 物理内存超配告警、轻量 TCP 探活与 `startupWarnings` 巡检。 |
| `name`、`stackPrefix`、`backupDir`                                                  | 在 `<stem>.lock.json` 锁存 12 位十六进制唯一实例指纹并自动登记至全局无敏 XDG 索引 (`codd ls` 全局盘点与跨 `codd`/`redd` 宿主机+端口冲突预警), 将指纹嵌入部署包目录、栈目录、容器名、数据/密钥卷、桥接网络、备份子目录、Helm Release 与 macOS `.plist`, 实现同机多实例零命名冲突。                                                                                   |
| `apps: [{ db, user }]`、`port`、`bindIp`                                            | 默认启用鉴权与 keyFile (单机自动单节点副本集支持多表事务)、按库隔离 `readWrite` 业务账号、独立只读 `backup` 账号、默认 `127.0.0.1` 回环绑定与 `27117` 安全端口 (向导推荐避开扫描段的 5 位端口)、严格白名单防注入校验、`.env`/`.env.secrets` (`0600`) 物理拆分以及带祖先链软链守卫与硬链排他写锁的状态落盘。                                                         |
| 可选保留与配额 (`keepDaily`、`keepWeekly`、`backupMinFreeMb`、`backupMaxTotalMb`)   | 随包构建容器化 `mongo-tools` (`secondaryPreferred` 优先从节点 `mongodump --gzip`), 内置四重磁盘防爆策略 (过期 `.partial` 清理、前置余量门禁、日/周硬链接轮转、总量配额裁剪并死守每库最新 1 份), 并提供 `make drill` 在独立 Unix Socket 沙箱 `mongod` 中完成零污染恢复演练与线上索引比对。                                                                           |

- **部署套件随编译器持续演进**: 当 `codd` 迭代出更稳妥的内核巡检、压缩策略或备份演练逻辑时, 升级 CLI (`codd update`) 后用同一份清单重新编译并同步, 存量实例即可平滑吃上最新最佳实践, 无需手工修改分散在各机上的运维脚本。
- **与业务仓库的清晰边界**: 业务项目只消费连接串, 共享数据库声明与 `*.lock.json` 收口在 `infra` 仓库 (同目录可与 `redis-*.json` 自然并存), 并通过全局 XDG 索引支持任意目录 `codd ls` 检索与裸名重跑; 需要当前目录零落盘时传 `--global-only` 即可。

```text
mongodb-shared.json + mongodb-shared.lock.json (可入库声明式源码)
  -->  codd (领域编译器)
  -->  dist/mongo-shared-<fp>/ (可随时重建的运行套件; 服务器长期持有 0600 .env.secrets)
```

## 要求

- **双运行时**: 优先使用 Bun, 无 Bun 时回退 Node.js (`>= 22.18.0`, 下限见本包 `engines.node`)。
- 零第三方运行时依赖 (所有模板资产已随包内建在 `assets/template/`)。
- 支持 macOS、Linux 与 Windows (启动器含 PATH 绝对化防劫持、独立 `bin/bunfig.toml` 隔离与 `dist/manifest.json` SHA-256 产物自证)。

## 安装

### 1. Homebrew (macOS / Linux)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时:

```shell
brew install iyowei/tap/codd
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测系统 `bun` 或 `node >= 22.18.0`; 若均缺失则自动安装隔离私有 Bun。无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `CODD_INSTALLER_URL` / `CODD_BUN_URL` / `CODD_REGISTRY`:

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# 自定义远程下载地址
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
# 默认官方源安装
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex

# 自定义远程下载地址
$env:CODD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:CODD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:CODD_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex
```

### 3. 免安装体验

```shell
# 使用 bun
bunx @iyowei/codd-cli

# 使用 node
npx @iyowei/codd-cli
```

### 4. 全局安装 (npm / bun)

```shell
npm install -g @iyowei/codd-cli
bun install -g @iyowei/codd-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build
chmod +x packages/codd-cli/bin/codd packages/codd-cli/bin/codd.mjs
ln -sf "$PWD/packages/codd-cli/bin/codd" ~/.local/bin/codd
```

也可在 shell 配置中设置化名:

```shell
alias codd="/path/to/clis/packages/codd-cli/bin/codd"
```

**Windows** (PowerShell):

```powershell
# 在仓库根执行 bun install && bun run build 后, 把 packages\codd-cli\bin 加入用户 PATH
$bin = "$env:USERPROFILE\tools\clis\packages\codd-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## 使用

```shell
# 打开 4 步交互式配置向导 (在当前目录保存 mongodb-<name>.json 与无敏伴生锁)
codd wizard

# 查看全局索引的全部实例、伴生锁指纹与跨工具端口冲突 (支持 --local 与 --json, 别名 ls)
codd list
codd list --local
codd ls --json

# 在当前目录导出 deploy.schema.json、mongodb-2c2g.example.json 与 Git 友好 .gitignore
codd init

# 要求当前目录零落盘时传 --global-only, 全部写入全局 XDG 数据目录
codd init --global-only
codd wizard --global-only

# 无参智能探测 (mongodb.json > 唯一 mongodb-*.json), 或显式传入路径 / 全局索引裸名
codd
codd mongodb-shared.json
codd -c mongodb-shared -o ./release-bundles

# 仅校验配置并预览公式推导结果, 不写入任何文件
codd mongodb-shared.json --dry-run

# 仅轮换业务库与备份账号密码 (FINGERPRINT、root 与 keyFile 保持不变, 一次性展示新口令)
codd mongodb-shared.json --rotate

# 通过 -- 终止旗标解析, 读取以短横线开头的清单文件名
codd -- -staging.json

# 安全迁移任意部署形态的 MongoDB (交互向导、SSH 隧道、改库名或离线归档)
codd migrate -i
codd migrate --from mongodb://127.0.0.1:27017/huso --from-ssh ops@old-host --to mongodb-shared.json --to-db links --dry-run
CODD_FROM_PASSWORD='...' codd migrate --from mongodb://reader@127.0.0.1:27017/huso --from-ssh ops@old-host --to mongodb-shared.json --to-db links --post-backup
codd migrate --from-archive ./huso.archive.gz --from-db huso --to mongodb-shared.json --to-db links

# 自更新或彻底卸载 (自动识别 Homebrew / 一键脚本 / bun / npm / pnpm / yarn / volta)
codd update --check
codd update
codd uninstall --dry-run
codd uninstall
```

## 命令与选项

| 命令 / 旗标                      | 说明                                                                                                                                                                                                                                                                                                                                                            |
| -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `codd wizard` / `-i`, `--wizard` | 打开交互式 4 步向导 (默认在当前目录保存服务优先 `mongodb-<name>.json` 与无敏伴生锁, 同名冲突支持原地更新或 4 级语义推导新建; 传 `--global-only` 时写入全局 XDG 目录)                                                                                                                                                                                            |
| `codd migrate [选项]`            | 安全迁移在线 MongoDB (支持 `--from-ssh`/`--to-ssh` 隧道) 或 `--from-archive` 离线归档至目标 URI 或 `codd` 清单 (`--from-db`/`--to-db`/`--map`、`--include`/`--exclude`、`-i/--wizard`、`--dry-run`、`--stream`、`--oplog`、`--drop`、`--strip-deprecated-index-options`、`--no-index-restore`、`--keep-archive`、`--post-backup`、`--tools`、`--yes`、`--json`) |
| `codd init` / `--init-schema`    | 在当前目录导出 `deploy.schema.json`、`mongodb-2c2g.example.json` 与仅忽略 `dist/` 和 `.env.secrets` 的 `.gitignore` (传 `--global-only` 时写入全局 XDG 数据目录)                                                                                                                                                                                                |
| `codd list` / `codd ls`          | 只读盘点全局 XDG 索引中全部实例、伴生锁指纹、缺失文件状态及跨工具端口冲突 (加 `--local` 仅查当前目录, 支持 `--json`, 零明文口令)                                                                                                                                                                                                                                |
| `codd lang [system\|en\|zh]`     | 查看或独立保存显示语言偏好 (`~/.config/codd/lang.json` / `%APPDATA%\codd\lang.json`, 默认 `system`)                                                                                                                                                                                                                                                             |
| `codd update`                    | 自动识别当前安装器升级到最新版, 源码软链态自动卸载并转全局重装 (`--check` / `--pm` / `--registry` / `--force` / `--verbose` / `--json`)                                                                                                                                                                                                                         |
| `codd uninstall`                 | 彻底卸载 CLI 与默认配置目录 (`--dry-run` / `--keep-config` / `-y` / `--pm` / `--verbose` / `--json`; 保留全局 XDG 数据目录)                                                                                                                                                                                                                                     |
| `codd [配置文件.json]`           | 按指定清单编译部署包 (无参时按 `mongodb.json` > 唯一 `mongodb-*.json` 智能探测; 显式传入裸名优先查当前目录, 未命中时自动回查全局 XDG 索引)                                                                                                                                                                                                                      |
| `-c`, `--config <文件路径>`      | 显式指定 JSON 配置文件路径或全局索引裸名 (与位置参数等效)                                                                                                                                                                                                                                                                                                       |
| `-o`, `--out <输出目录>`         | 指定部署安装包的导出目录 (默认 `<清单目录>/dist`, `--global-only` 默认全局数据目录下 `dist/`; 相对 `-o` 按当前目录解析)                                                                                                                                                                                                                                         |
| `--local`                        | 仅在 `codd ls` / `codd list` 下生效, 限制只扫描当前目录清单与伴生锁 (与 `--global-only` 互斥)                                                                                                                                                                                                                                                                   |
| `--global-only`                  | 零当前目录落盘模式: 将无敏锁落盘于全局 XDG 状态目录 (`~/.local/state/codd/instances/`), 编译后的 `dist/` 存入全局 XDG 数据目录 (`~/.local/share/codd/dist/` / `CODD_HOME`)                                                                                                                                                                                      |
| `--rotate`                       | 仅轮换业务库与备份账号密码 (`FINGERPRINT`、`root` 与 `keyFile` 保持不变, 本次一次性展示新口令)                                                                                                                                                                                                                                                                  |
| `--rotate-all`                   | 轮换包含 `root` 与 `keyFile` 在内的全部密钥 (仅限全新部署前使用, 本次一次性展示新凭据)                                                                                                                                                                                                                                                                          |
| `--bootstrap`                    | 保留当前指纹并重出首次凭据与 `.env.secrets` / `create-secret.sh` (仅限尚未首次部署的实例; 与 `--rotate*` 互斥)                                                                                                                                                                                                                                                  |
| `--new-fingerprint`              | 生成全新的 12 位实例唯一指纹 (同台服务器并行部署新实例时使用)                                                                                                                                                                                                                                                                                                   |
| `--dry-run`                      | 仅校验配置并预览公式推导结果, 不写入任何文件、绝不输出 `ephemeralCredentials` (向导模式亦跳过保存清单)                                                                                                                                                                                                                                                          |
| `--json`                         | 以结构化 JSON 格式输出至 `stdout` (覆盖 `--help` / `--version` / `init` / `list` / `lang` / `update` / `uninstall` / `--dry-run` 与部署包生成, 新凭据仅通过 `ephemeralCredentials` 显式输出; 错误至 `stderr` 并禁用交互向导)                                                                                                                                    |
| `--lang <system\|en\|zh>`        | 单次覆盖当前执行的界面语言 (另支持环境变量 `CODD_LANG` / `CLIS_LANG`)                                                                                                                                                                                                                                                                                           |
| `--`                             | 终止旗标解析, 其后参数均按位置清单路径处理                                                                                                                                                                                                                                                                                                                      |
| `-V`, `-v`, `--version`          | 打印当前已安装的 CLI 版本号                                                                                                                                                                                                                                                                                                                                     |
| `-h`, `--help`                   | 打印帮助说明                                                                                                                                                                                                                                                                                                                                                    |

## 退出码

- `0`: 成功完成 (含 `--help`、`--version`、`init`、`list`、`--dry-run`、`lang`、`update` 及 `uninstall`)。
- `1`: 参数错误、清单校验失败、无参多候选冲突 (`AMBIGUOUS_MANIFEST`)、`update`/`uninstall` 失败、伴生锁损坏或磁盘读写失败。
- `130`: 交互式向导被用户取消 (`Ctrl+C` 或输入流提前关闭)。

## 环境变量

- `CODD_STATE_HOME` / `CODD_HOME`: 自定义全局 XDG 状态目录 (保存全局 `index.json` 与 `--global-only` 锁; 优先级 `CODD_STATE_HOME` > `CODD_HOME/state` > POSIX `$XDG_STATE_HOME/codd` 或 `~/.local/state/codd`, Windows `%LOCALAPPDATA%\codd\state`) 与全局 XDG 数据目录 (保存 `--global-only` `dist/` 产物与 `init --global-only` 模板; `CODD_HOME` > POSIX `$XDG_DATA_HOME/codd` 或 `~/.local/share/codd`, Windows `%LOCALAPPDATA%\codd`)。与 `~/.config/codd/` 配置目录物理隔离, 确保 `codd uninstall` 不会误删索引与产物。
- `CODD_FROM_PASSWORD` / `CODD_TO_PASSWORD` / `CODD_TO_APP_PASSWORD`: `codd migrate` 源端、目标端 root 与可选阶段 4 业务账号验真密码环境变量 (严禁经命令行参数或 URI 内联明文传密, 防进程列表与 Shell 历史泄露)。
- `CODD_LANG` / `CLIS_LANG`: 覆盖显示语言偏好 (`system` / `en` / `zh`, 优先级低于 `--lang`, 高于 `~/.config/codd/lang.json`)。
- `CODD_THEME`: 显式指定 `light` 或 `dark` 切换浅色/深色终端配色主题 (未设置时自动读取 `COLORFGBG`, 默认深色)。
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色转义 (`stdout` 与 `stderr` 同时各自独立判定 `isTTY`, 重定向至非 TTY 流时严格降级为纯文本)。
- `CODD_TEMPLATE_DIR`: 覆盖内置 `assets/template/` 模板根目录的自定义路径。
- `CODD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `codd update` 在未传 `--registry` 时按优先级采用的 npm 注册表地址。

## 生成物与凭据生命周期

- **`<清单目录>/<stem>.lock.json` (可入库无敏伴生锁, `0644`)**: 与清单文件严格一对一锚定 (`mongodb-shared.json` -> `mongodb-shared.lock.json`), 仅记录 12 位 `fingerprint`、目标宿主机/端口摘要、系统账号名、`primaryAppDb` 与 `provisionedApps` 列表; 本机与仓库绝不持久保存任何密码或 `keyFile`。
- **`~/.local/state/codd/index.json` (全局无敏 XDG 状态索引)**: 每次正式编译自动登记, 支撑跨目录 `codd ls` 全局盘点、裸名查找与跨 `codd`/`redd` 宿主机+端口冲突预警。需要当前目录零落盘时传 `--global-only`, 锁落盘于 `<stateDir>/instances/<fp>.lock.json`, `dist/` 写入全局数据目录 (`~/.local/share/codd/dist/` / `CODD_HOME`)。
- **`<清单目录>/dist/<前缀>-<实例名>-<指纹>/` (可随时重建的运行包)**:
  - **Podman**: `.env` (纯非敏感配置, 随时覆写)、`.env.secrets` (`0600`, **仅**首次建库、`--bootstrap` 或 `--new-fingerprint` 产出, 线上由服务器长期持有; 二次更新、增量加库与 `--rotate`/`--rotate-all` 均不再产出 `.env.secrets`)、`podman-compose.yml`、`mongod.conf`、`Makefile` (`check-env`、`add-extra-app`、`apply-secrets`、`tune-host`、`up`、`backup`、`drill`) 及容器化 `mongo-tools`。
  - **Kubernetes (Helm)**: 便携 `chart/`、零明文 `values.generated.yaml`、`deploy.sh` (`0700`, 绝不误覆写既有 Secret)、`create-secret.sh` (`0700`, **仅**首次且未配置 `existingSecret` 时产出) 以及增量加库时的零明文 `patch-secret-apps.sh` (`0700`)。
- **一次性凭据交付**: 仅在首次建库、增量新增业务库、`--rotate` 或 `--rotate-all` 真正产生新口令时, 在终端输出一次性凭据卡片 (及 `--json` `ephemeralCredentials`); 二次无敏更新与 `--dry-run` 严格不输出任何凭据。

## 遵循的社区最佳实践

`codd` 遵循以下六项 CLI 规范:

- **AI Agent 友好与确定性执行**: 禁止在清单手写 `overrides` 与 `fingerprint`, 缓存、连接数与 oplog 全由硬件公式确定性算出; 本地伴生锁零明文且可安全入库; 支持清单驱动的非交互生成、`--dry-run` 落盘前校验、结构化 `--json` 输出与错误载荷 (含 `AMBIGUOUS_MANIFEST`), 退出码明确, 也可直接调用 `@iyowei/codd` 可编程 API。
- **[clig.dev](https://clig.dev)**: `stdout`/`stderr` 分流、面向人类的 4 步交互向导兼顾非 TTY / `--dry-run` 自动化安全、完整的 `--help` 与即时输入校验反馈。
- **POSIX & GNU 规范**: 标准 `-h` / `--help`、`-V` / `--version`、通过 `--` 终止选项解析 (如 `codd -- -staging.json`) 以及清晰退出码 (`0` / `1` / `130`)。
- **[`NO_COLOR`](https://no-color.org)**: 尊重非空 `NO_COLOR`、`TERM=dumb` 与双流各自 `isTTY` 自动去色降级。
- **XDG Base Directory**: 语言偏好存于 `$XDG_CONFIG_HOME/codd/lang.json` (`~/.config/codd/lang.json` / `%APPDATA%\codd\lang.json`), 全局无敏索引与 `--global-only` 锁存于 `$XDG_STATE_HOME/codd` (`~/.local/state/codd` / `%LOCALAPPDATA%\codd\state`), `--global-only` 产物存于 `$XDG_DATA_HOME/codd` (`~/.local/share/codd` / `%LOCALAPPDATA%\codd`), 独立运行时隔离于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 基于 [`@iyowei/codd`](https://www.npmjs.com/package/@iyowei/codd) API 主包构建 CLI 薄壳, 默认静默简洁, 明确的配置优先级 (`--lang` > `CODD_LANG` > `CLIS_LANG` > `lang.json` > 系统语言)。

## 开发

环境准备、常用命令、双运行时验证与提交钩子, 见 [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)。

## 文档

- [命令面与交互契约](https://github.com/iyowei/clis/blob/main/packages/codd-cli/docs/designs/cli-surface.md)
- [数据库迁移设计 (`codd migrate`)](https://github.com/iyowei/clis/blob/main/packages/codd/docs/designs/migration.md)
- [无敏伴生状态与凭据物理拆分决策 (ADR 0041)](https://github.com/iyowei/clis/blob/main/docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)
- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)
- [codd 产品文档入口](https://github.com/iyowei/clis/blob/main/packages/codd/docs/README.md)
- [可编程 API 包 (`@iyowei/codd`)](https://github.com/iyowei/clis/blob/main/packages/codd/README.zh-CN.md)

# @iyowei/rig-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/rig-cli/README.md) | **中文**

服务端工程与容器就绪度门禁 (12-Factor / 容器 / 编排 / 技术栈)。

本 CLI 是套在可编程 API 主包 [`@iyowei/rig`](https://github.com/iyowei/clis/tree/main/packages/rig#readme) 外层的参数解析与终端渲染薄壳。若需在脚本或自动化中编程调用, 请直接使用 `@iyowei/rig`。

## 运行要求

- **双运行时与装包差异**: Homebrew、`install.sh` 一键脚本、仓内 `bin/rig` 启动器与 `bunx @iyowei/rig-cli` 均可在纯 Bun 或纯 Node.js (`>= 22.18.0`) 环境下直接运行; 而 `npx` 以及 `npm install -g` / `bun install -g` 全局装包生成的软链指向 `bin/rig.mjs` (`#!/usr/bin/env node`), 需由 OS 先拉起宿主 `node` (`>= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 的主机请用「1. Homebrew」、「2. 一键脚本安装」、「3. `bunx`」或「5. 本地源码运行」。
- **宿主机**: 支持 macOS、Linux 与 Windows (自带防 `cwd` 劫持启动器与产物 SHA-256 自证)。
- **零第三方运行时依赖**。

## 安装

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm 与 Homebrew Tap)。以下渠道 1-4 在正式首发后即可直接使用; 首发前请通过 **5. 本地源码运行**。

### 1. Homebrew (macOS / Linux 推荐)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并生成免 Node 启动入口:

```shell
brew install iyowei/tap/rig
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测本机 `bun` 或 `node >= 22.18.0`; 若均未安装, 默认下载校验后装入 `~/.local/share/clis/runtime` 隔离私有 Bun (不污染全局环境) 并生成无需 Node 的 `~/.local/bin/rig` 启动入口。外网脚本通过仓内 [install.sh](https://github.com/iyowei/clis/blob/main/packages/rig-cli/install.sh) 转发至仓根主安装器 (`--installer-url` 指定主安装器镜像); 无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `RIG_INSTALLER_URL` / `RIG_BUN_URL` / `RIG_REGISTRY`:

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.sh \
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
# 默认安装
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.ps1 `
  | iex

# 自定义远程下载地址
$env:RIG_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:RIG_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:RIG_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/rig-cli/install.ps1 `
  | iex
```

### 3. 免安装体验

```shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx @iyowei/rig-cli

# 使用 node (需宿主具备 node >= 22.18.0)
npx @iyowei/rig-cli
```

### 4. 全局安装 (npm / bun)

> **注意**: 通过 `npm install -g` 或 `bun install -g` 全局装包生成的软链指向 `bin/rig.mjs` (`#!/usr/bin/env node`), 需宿主 `PATH` 中有 `node` (`>= 22.18.0`); 纯 Bun 无 Node 的主机请使用上方 Homebrew 或一键脚本安装。

```shell
npm install -g @iyowei/rig-cli
bun install -g @iyowei/rig-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build

chmod +x packages/rig-cli/bin/rig packages/rig-cli/bin/rig.mjs
ln -sf "$PWD/packages/rig-cli/bin/rig" ~/.local/bin/rig
```

**Windows** (PowerShell):

```powershell
# 先执行 bun install && bun run build, 再将 packages\rig-cli\bin 加入用户 PATH
$bin = "$env:USERPROFILE\tools\clis\packages\rig-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## 用法

```shell
# 严格审计当前服务端工程或输出 External Verifier JSON v1 信封
rig . --strict
rig . --strict --json

# 联动检查外部 infra compose 编排并指定单服务
rig . --compose ../infra/hosts/woz/compose.yaml --service my-svc --strict

# 单条规则靶向复测、只读容器运行态实测与跨提交基线差分
rig . --rule container:non-root-user --strict
rig . --runtime --strict --json
rig . --save-baseline && rig . --diff

# 诊断环境、列出内置规则、生成初始配置或切换语言
rig doctor
rig rules
rig init
rig lang zh
rig --version
rig --help
```

> **`--json` 输出口径**: 门禁通过写向 `stdout` (`{ ok: true, report }`, 退 `0`); 门禁未通过写向 `stdout` (`{ ok: false, code: "GATE_FAILED", report }`, 退 `1`); 参数或运行期错误写向 `stderr` (`{ ok: false, error: { code, message } }`, 退 `1`)。

### 运行态资源预算

当 `rig . --runtime` 拉起临时只读容器时, 可在 `.rig.json` 配置预算, 通过 `stats --no-stream` 采样 `MemUsage` / `CPUPerc` 并核验稳态:

```json
{
  "runtime": {
    "enabled": true,
    "memoryLimitMb": 32,
    "memoryGrowthLimitMb": 4,
    "cpuLimitPct": 5,
    "statsIntervalMs": 1000
  }
}
```

对应启用 `12f:runtime-memory-budget`、`12f:runtime-memory-growth` 与 `12f:runtime-cpu-budget`。静态容器审计还会在 `Containerfile` 出现 `HEALTHCHECK` 时给出 `container:oci-healthcheck` 告警 (OCI 格式会丢弃该指令)。

## 命令与旗标

| 命令 / 旗标                 | 说明                                                                                             |
| --------------------------- | ------------------------------------------------------------------------------------------------ |
| `rig [dir]`                 | 审计服务端工程 (`--strict`、`--preset`、`--only`、`--skip`、`--rule`、`--compose`、`--runtime`)  |
| `rig doctor [dir]`          | 诊断 Bun/Node 运行时、Podman/Docker 引擎、探测技术栈与配置文件                                   |
| `rig rules [--probe <id>]`  | 列出全部内置检查规则 (`container` / `compose` / `twelve-factor` / `stack`)                       |
| `rig init [dir]`            | 生成初始 `.rig.json` 配置 (`--force` 覆盖既有文件)                                               |
| `rig baseline [dir]`        | 查看本地历史基线记录 (`--save-baseline` / `--diff`)                                              |
| `rig lang [system\|en\|zh]` | 查看或持久化显示语言偏好 (`~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`)                 |
| `rig update`                | 自动识别安装来源升级到最新版 (`--check`、`--pm`、`--registry`、`--force`、`--verbose`、`--json`) |
| `rig uninstall`             | 彻底卸载 CLI 与配置 (`--dry-run`、`--keep-config`、`-y/--yes`、`--pm`、`--verbose`、`--json`)    |
| `--json`                    | 以结构化 JSON 输出至 `stdout`, 错误载荷输出至 `stderr`                                           |
| `--lang <system\|en\|zh>`   | 单次覆盖显示语言                                                                                 |
| `--`                        | 终止选项解析, 其后参数按位置参数处理                                                             |
| `-V, --version`             | 输出当前版本号                                                                                   |
| `-h, --help`                | 显示帮助信息                                                                                     |

## 退出码

- `0`: 门禁通过或查询成功 (含 `--help`、`--version`、`doctor`、`rules`、`lang`、`update`、`uninstall`)。
- `1`: 门禁未通过 (`GATE_FAILED`)、参数错误或运行期错误。
- `130`: 收到 `SIGINT` / `SIGTERM` 中断退出。

## 环境变量

- `RIG_LANG` / `CLIS_LANG`: 覆盖显示语言 (`system` / `en` / `zh`, 优先级次于 `--lang`, 高于 `~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`)。
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色并降级为纯文本。
- `RIG_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `rig update` 使用的自定义 npm 注册表地址。
- `RIG_INSTALLER_URL` / `RIG_BUN_URL`: 一键安装脚本使用的自定义镜像地址。

## 遵循的标准与最佳实践

- **AI-Agent 友好与确定性执行**: `stdout` 输出结构化 `--json`, `stderr` 统一输出 `{ ok: false, error: { code, message } }` 报错载荷。
- **[clig.dev](https://clig.dev)**: `stdout` 与 `stderr` 严格分流、可操作报错提示、全命令支持 `-h`/`--help`。
- **POSIX 与 GNU 惯例**: `-h`/`--help`、`-V`/`--version`、`--` 选项终止符与确定性退出码 (`0` / `1`)。
- **[`NO_COLOR`](https://no-color.org)**: 遵守非空 `NO_COLOR`、`TERM=dumb` 与非 TTY 纯文本降级。
- **XDG 基础目录**: 语言偏好存放于 `$XDG_CONFIG_HOME/rig/lang.json` (`~/.config/rig/lang.json` / `%APPDATA%\rig\lang.json`), 私有运行时存放于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 薄壳与核心逻辑解耦, 配置优先级固定为 `--lang` > `RIG_LANG` > `CLIS_LANG` > `lang.json` > 操作系统语言。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [可编程 API 主包 (`@iyowei/rig`)](https://github.com/iyowei/clis/blob/main/packages/rig/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT

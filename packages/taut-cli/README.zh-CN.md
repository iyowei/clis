# @iyowei/taut-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/taut-cli/README.md) | **中文**

代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净)。

本 CLI 是套在可编程 API 主包 [`@iyowei/taut`](https://github.com/iyowei/clis/tree/main/packages/taut#readme) 外层的参数解析与终端渲染薄壳。若需在脚本或自动化中编程调用, 请直接使用 `@iyowei/taut`。

## 运行要求

- **双运行时与装包差异**: Homebrew、`install.sh` 一键脚本、仓内 `bin/taut` 启动器与 `bunx @iyowei/taut-cli` 均可在纯 Bun 或纯 Node.js (`>= 22.18.0`) 环境下直接运行; 而 `npx` 以及 `npm install -g` / `bun install -g` 全局装包生成的软链指向 `bin/taut.mjs` (`#!/usr/bin/env node`), 需由 OS 先拉起宿主 `node` (`>= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 的主机请用「1. Homebrew」、「2. 一键脚本安装」、「3. `bunx`」或「5. 本地源码运行」。
- **宿主机**: 支持 macOS、Linux 与 Windows (自带防 `cwd` 劫持启动器与产物 SHA-256 自证)。
- **零第三方运行时依赖**。

## 安装

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm 与 Homebrew Tap)。以下渠道 1-4 在正式首发后即可直接使用; 首发前请通过 **5. 本地源码运行**。

### 1. Homebrew (macOS / Linux 推荐)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并生成免 Node 启动入口:

```shell
brew install iyowei/tap/taut
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测本机 `bun` 或 `node >= 22.18.0`; 若均未安装, 默认下载校验后装入 `~/.local/share/clis/runtime` 隔离私有 Bun (不污染全局环境) 并生成无需 Node 的 `~/.local/bin/taut` 启动入口。外网脚本通过仓内 [install.sh](https://github.com/iyowei/clis/blob/main/packages/taut-cli/install.sh) 转发至仓根主安装器 (`--installer-url` 指定主安装器镜像); 无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `TAUT_INSTALLER_URL` / `TAUT_BUN_URL` / `TAUT_REGISTRY`:

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.ps1 `
  | iex

# 自定义远程下载地址
$env:TAUT_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:TAUT_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:TAUT_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/taut-cli/install.ps1 `
  | iex
```

### 3. 免安装体验

```shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx @iyowei/taut-cli

# 使用 node (需宿主具备 node >= 22.18.0)
npx @iyowei/taut-cli
```

### 4. 全局安装 (npm / bun)

> **注意**: 通过 `npm install -g` 或 `bun install -g` 全局装包生成的软链指向 `bin/taut.mjs` (`#!/usr/bin/env node`), 需宿主 `PATH` 中有 `node` (`>= 22.18.0`); 纯 Bun 无 Node 的主机请使用上方 Homebrew 或一键脚本安装。

```shell
npm install -g @iyowei/taut-cli
bun install -g @iyowei/taut-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build

chmod +x packages/taut-cli/bin/taut packages/taut-cli/bin/taut.mjs
ln -sf "$PWD/packages/taut-cli/bin/taut" ~/.local/bin/taut
```

**Windows** (PowerShell):

```powershell
# 先执行 bun install && bun run build, 再将 packages\taut-cli\bin 加入用户 PATH
$bin = "$env:USERPROFILE\tools\clis\packages\taut-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## 用法

```shell
# 执行默认命令或输出结构化 JSON
taut
taut --json

# 采样存量进程或派生命令的运行态内存/CPU 稳态
taut --runtime-pid 1234 --runtime-max-rss-mb 32 --json
taut --runtime-cmd my-server --runtime-arg server.js --runtime-window-ms 5000 --json

# 查看或切换显示语言 (默认 system 自动跟随操作系统语言)
taut lang
taut lang zh
taut --lang zh

# 查看版本 / 帮助、自更新检查或卸载预览
taut --version
taut --help
taut update --check
taut uninstall --dry-run
```

> **`--json` 输出口径**: 成功载荷写向 `stdout` (`{ ok: true, ... }`, 退 `0`); 失败载荷写向 `stderr` (`{ ok: false, error: { code, message } }`, 退 `1`)。

## 命令与旗标

| 命令 / 旗标                    | 说明                                                                                             |
| ------------------------------ | ------------------------------------------------------------------------------------------------ |
| `taut lang [system\|en\|zh]`   | 查看或持久化显示语言偏好 (`~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`)               |
| `taut update`                  | 自动识别安装来源升级到最新版 (`--check`、`--pm`、`--registry`、`--force`、`--verbose`、`--json`) |
| `taut uninstall`               | 彻底卸载 CLI 与配置 (`--dry-run`、`--keep-config`、`-y/--yes`、`--pm`、`--verbose`、`--json`)    |
| `--json`                       | 以结构化 JSON 输出至 `stdout`, 错误载荷输出至 `stderr`                                           |
| `--only <dims>`                | 按逗号筛选运行维度 (`dead`、`copy`、`artifact`、`runtime`, 默认 `dead,copy,artifact`)            |
| `--runtime-pid <pid>`          | 采样存量进程的 RSS 峰值、窗口增长、平均 CPU 与线程数峰值                                         |
| `--runtime-cmd <cmd>`          | 零 shell 派生受测命令并采样, 结束后发送 `SIGTERM` 清理                                           |
| `--runtime-arg <arg>`          | `--runtime-cmd` 的参数 (可重复传入)                                                              |
| `--runtime-window-ms <ms>`     | 采样窗口毫秒数 (`1000..30000`, 默认 `5000`)                                                      |
| `--runtime-interval-ms <ms>`   | 采样间隔毫秒数 (`100..5000`, 默认 `500`)                                                         |
| `--runtime-max-rss-mb <mb>`    | RSS 峰值预算 (MiB)                                                                               |
| `--runtime-max-anon-mb <mb>`   | `RssAnon` 峰值预算 (MiB, Linux `/proc`)                                                          |
| `--runtime-max-cpu-pct <pct>`  | 平均 CPU 占用预算 (百分比, 单核满载 = `100`)                                                     |
| `--runtime-max-growth-mb <mb>` | 采样窗口内 RSS 增长上限 (MiB, 默认 `16`)                                                         |
| `--strict`                     | 严格门禁: 告警视同失败 (退出 `1`), 缺失必需第三方工具退出 `3`                                    |
| `--diff <file>`                | 与历史 `--json` 报告基线对比                                                                     |
| `--lang <system\|en\|zh>`      | 单次覆盖显示语言                                                                                 |
| `--`                           | 终止选项解析, 其后参数按位置参数处理                                                             |
| `-V, --version`                | 输出当前版本号                                                                                   |
| `-h, --help`                   | 显示帮助信息                                                                                     |

## 退出码

- `0`: 执行成功 (含 `--help`、`--version`、`lang`、`update` 与 `uninstall`)。
- `1`: 参数错误或运行期错误。

## 环境变量

- `TAUT_LANG` / `CLIS_LANG`: 覆盖显示语言 (`system` / `en` / `zh`, 优先级次于 `--lang`, 高于 `~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`)。
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色并降级为纯文本。
- `TAUT_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `taut update` 使用的自定义 npm 注册表地址。
- `TAUT_INSTALLER_URL` / `TAUT_BUN_URL`: 一键安装脚本使用的自定义镜像地址。

## 遵循的标准与最佳实践

- **AI-Agent 友好与确定性执行**: `stdout` 输出结构化 `--json`, `stderr` 统一输出 `{ ok: false, error: { code, message } }` 报错载荷。
- **[clig.dev](https://clig.dev)**: `stdout` 与 `stderr` 严格分流、可操作报错提示、全命令支持 `-h`/`--help`。
- **POSIX 与 GNU 惯例**: `-h`/`--help`、`-V`/`--version`、`--` 选项终止符与确定性退出码 (`0` / `1`)。
- **[`NO_COLOR`](https://no-color.org)**: 遵守非空 `NO_COLOR`、`TERM=dumb` 与非 TTY 纯文本降级。
- **XDG 基础目录**: 语言偏好存放于 `$XDG_CONFIG_HOME/taut/lang.json` (`~/.config/taut/lang.json` / `%APPDATA%\taut\lang.json`), 私有运行时存放于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 薄壳与核心逻辑解耦, 配置优先级固定为 `--lang` > `TAUT_LANG` > `CLIS_LANG` > `lang.json` > 操作系统语言。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [可编程 API 主包 (`@iyowei/taut`)](https://github.com/iyowei/clis/blob/main/packages/taut/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT

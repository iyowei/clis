# @iyowei/reel-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/reel-cli/README.md) | **中文**

高清终端演示视频与 GIF 渲染器 (VHS / 1080P / 居中浮窗)。

本 CLI 是套在可编程 API 主包 [`@iyowei/reel`](https://github.com/iyowei/clis/tree/main/packages/reel#readme) 外层的参数解析与终端渲染薄壳。若需在脚本或自动化中编程调用, 请直接使用 `@iyowei/reel`。

## 运行要求

- **双运行时与装包差异**: Homebrew、`install.sh` 一键脚本、仓内 `bin/reel` 启动器与 `bunx @iyowei/reel-cli` 均可在纯 Bun 或纯 Node.js (`>= 22.18.0`) 环境下直接运行; 而 `npx` 以及 `npm install -g` / `bun install -g` 全局装包生成的软链指向 `bin/reel.mjs` (`#!/usr/bin/env node`), 需由 OS 先拉起宿主 `node` (`>= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 的主机请用「1. Homebrew」、「2. 一键脚本安装」、「3. `bunx`」或「5. 本地源码运行」。
- **宿主机**: 支持 macOS、Linux 与 Windows (自带防 `cwd` 劫持启动器与产物 SHA-256 自证)。
- **零第三方运行时依赖**。

## 安装

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm 与 Homebrew Tap)。以下渠道 1-4 在正式首发后即可直接使用; 首发前请通过 **5. 本地源码运行**。

### 1. Homebrew (macOS / Linux 推荐)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并生成免 Node 启动入口:

```shell
brew install iyowei/tap/reel
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测本机 `bun` 或 `node >= 22.18.0`; 若均未安装, 默认下载校验后装入 `~/.local/share/clis/runtime` 隔离私有 Bun (不污染全局环境) 并生成无需 Node 的 `~/.local/bin/reel` 启动入口。外网脚本通过仓内 [install.sh](https://github.com/iyowei/clis/blob/main/packages/reel-cli/install.sh) 转发至仓根主安装器 (`--installer-url` 指定主安装器镜像); 无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `REEL_INSTALLER_URL` / `REEL_BUN_URL` / `REEL_REGISTRY`:

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.ps1 `
  | iex

# 自定义远程下载地址
$env:REEL_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:REEL_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:REEL_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/reel-cli/install.ps1 `
  | iex
```

### 3. 免安装体验

```shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx @iyowei/reel-cli

# 使用 node (需宿主具备 node >= 22.18.0)
npx @iyowei/reel-cli
```

### 4. 全局安装 (npm / bun)

> **注意**: 通过 `npm install -g` 或 `bun install -g` 全局装包生成的软链指向 `bin/reel.mjs` (`#!/usr/bin/env node`), 需宿主 `PATH` 中有 `node` (`>= 22.18.0`); 纯 Bun 无 Node 的主机请使用上方 Homebrew 或一键脚本安装。

```shell
npm install -g @iyowei/reel-cli
bun install -g @iyowei/reel-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build

chmod +x packages/reel-cli/bin/reel packages/reel-cli/bin/reel.mjs
ln -sf "$PWD/packages/reel-cli/bin/reel" ~/.local/bin/reel
```

**Windows** (PowerShell):

```powershell
# 先执行 bun install && bun run build, 再将 packages\reel-cli\bin 加入用户 PATH
$bin = "$env:USERPROFILE\tools\clis\packages\reel-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

## 用法

```shell
# 检查本机 vhs / ffmpeg / ffprobe 环境
reel doctor

# 将已有 VHS .tape 渲染为清晰 1080P 30fps 居中 macOS 浮窗 MP4
reel packages/fan-cli/docs/assets/demo.tape

# 一次录屏同时导出中文界面 MP4 与 GIF
reel packages/fan-cli/docs/assets/demo.tape -o demo.mp4 -o demo.gif --demo-lang zh

# 免写 .tape 直接录制命令列表
reel --cmd "fan max" --cmd "fan auto" -o fan.mp4 --fps 30 --resolution 1080p

# 仅预览渲染计划与生成的 tape, 不调用 vhs/ffmpeg
reel demo.tape --dry-run --json

# 查看或切换显示语言 (默认 system 自动跟随操作系统语言)
reel lang
reel lang zh
reel --lang en

# 查看版本 / 帮助、自更新检查或卸载预览
reel --version
reel --help
reel update --check
reel uninstall --dry-run
```

> **`--json` 输出口径**: 成功载荷写向 `stdout` (`{ ok: true, ... }`, 退 `0`); 失败载荷写向 `stderr` (`{ ok: false, error: { code, message } }`, 退 `1`)。

## 命令与旗标

| 命令 / 旗标                     | 说明                                                                                             |
| ------------------------------- | ------------------------------------------------------------------------------------------------ |
| `reel <demo.tape> [选项]`       | 以真 30/60fps + 居中 macOS 浮窗 + BT.709 高画质渲染已有 `.tape`                                  |
| `reel --cmd "<命令>" [选项]`    | 免写 `.tape` 直接录制一条或多条终端命令                                                          |
| `reel doctor`                   | 体检本机 `vhs`、`ffmpeg`、`ffprobe` 可用性与版本                                                 |
| `reel themes`                   | 列出内置配色主题与分辨率预设                                                                     |
| `-o, --output <路径>`           | 输出文件路径 (`.mp4` / `.webm` / `.gif`, 可重复传参一次导出多格式)                               |
| `-r, --resolution <值>`         | 分辨率预设 (`720p` / `1080p` / `1440p` / `4k`) 或 `WxH` (默认 `1080p`)                           |
| `--fps <n>`                     | 真恒定帧率 (`10..60`, 默认 `30`)                                                                 |
| `--chrome <macos\|none>`        | 居中 macOS 浮窗 (含柔和投影与 1px 高光描边) 或无外框铺满 (默认 `macos`)                          |
| `--theme <名称>` / `--bg <hex>` | 覆盖终端主题 (默认 `TokyoNight`) 与舞台背景色 (默认 `#0f111a`)                                   |
| `--font <字体>` / `--font-size` | 覆盖终端字体族与像素字号 (默认按目标分辨率自适应放大)                                            |
| `--crf <n>` / `--preset <预设>` | 编码质量 CRF (`0..35`, 默认 `14`) 与 x264 预设 (默认 `slow`)                                     |
| `-e, --env <KEY=VAL>`           | 向录屏子进程透传自定义环境变量 (可重复传参)                                                      |
| `--demo-lang <system\|zh\|en>`  | 设置被录制内容的语言环境 (`CLIS_LANG` / `LANG` / `LC_ALL`, 默认 `system`)                        |
| `--dry-run`                     | 仅预览布局与生成的 `.tape`, 不执行录屏和编码                                                     |
| `reel lang [system\|en\|zh]`    | 查看或持久化显示语言偏好 (`~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`)               |
| `reel update`                   | 自动识别安装来源升级到最新版 (`--check`、`--pm`、`--registry`、`--force`、`--verbose`、`--json`) |
| `reel uninstall`                | 彻底卸载 CLI 与配置 (`--dry-run`、`--keep-config`、`-y/--yes`、`--pm`、`--verbose`、`--json`)    |
| `--json`                        | 以结构化 JSON 输出至 `stdout`, 错误载荷输出至 `stderr`                                           |
| `--lang <system\|en\|zh>`       | 单次覆盖显示语言                                                                                 |
| `--`                            | 终止选项解析, 其后参数按位置参数处理                                                             |
| `-V, --version`                 | 输出当前版本号                                                                                   |
| `-h, --help`                    | 显示帮助信息                                                                                     |

## 退出码

- `0`: 执行成功 (含 `--help`、`--version`、`lang`、`update` 与 `uninstall`)。
- `1`: 参数错误或运行期错误。

## 环境变量

- `REEL_LANG` / `CLIS_LANG`: 覆盖显示语言 (`system` / `en` / `zh`, 优先级次于 `--lang`, 高于 `~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`)。
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色并降级为纯文本。
- `REEL_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `reel update` 使用的自定义 npm 注册表地址。
- `REEL_INSTALLER_URL` / `REEL_BUN_URL`: 一键安装脚本使用的自定义镜像地址。

## 遵循的标准与最佳实践

- **AI-Agent 友好与确定性执行**: `stdout` 输出结构化 `--json`, `stderr` 统一输出 `{ ok: false, error: { code, message } }` 报错载荷。
- **[clig.dev](https://clig.dev)**: `stdout` 与 `stderr` 严格分流、可操作报错提示、全命令支持 `-h`/`--help`。
- **POSIX 与 GNU 惯例**: `-h`/`--help`、`-V`/`--version`、`--` 选项终止符与确定性退出码 (`0` / `1`)。
- **[`NO_COLOR`](https://no-color.org)**: 遵守非空 `NO_COLOR`、`TERM=dumb` 与非 TTY 纯文本降级。
- **XDG 基础目录**: 语言偏好存放于 `$XDG_CONFIG_HOME/reel/lang.json` (`~/.config/reel/lang.json` / `%APPDATA%\reel\lang.json`), 私有运行时存放于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 薄壳与核心逻辑解耦, 配置优先级固定为 `--lang` > `REEL_LANG` > `CLIS_LANG` > `lang.json` > 操作系统语言。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [可编程 API 主包 (`@iyowei/reel`)](https://github.com/iyowei/clis/blob/main/packages/reel/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT

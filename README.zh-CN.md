# clis

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](README.md) | **中文**

我自己日常开发写的 CLI 工具集合, 也给 AI Agent 当一套带护栏的确定性执行工具。仓库以 monorepo 方式管理, 每个独立工具默认拆成「可编程 API 主包 (`@iyowei/<name>`) + CLI 薄壳包 (`@iyowei/<name>-cli`)」对称双包。所有的包都在 `packages/` 下, 文档从各自的 `README.md` 看起。

## 为什么是 CLI

最初建这个仓, 只是把平时敲烦了的活攒成几个顺手命令。用 AI 写代码、配环境越久, 越看清一条界线: 大模型擅长推理、拆解和拍方案, 但一碰到删文件、改系统、算配置、控硬件这种必须 100% 确定的活, 概率模型就靠不住。这类操作容不得模型临场发挥, 还是得交给带护栏的确定性工具来执行。

这套做法的实际手感很像拿 AI 给 Apple `osascript` 当自然语言外壳: 不用写一大堆长篇提示词去约束每一步, 也不用给每个工具套一层常驻 MCP Server。把确定性的事写成 CLI, 外面只配一点薄薄的 Skill, 就能把 AI 推到自然语言操控这一层, 实际用下来特别顺手。算起成本也划算: 挂一堆 MCP Server, 每轮对话都要把全套 Tool Schema 塞进上下文, 哪怕这轮根本用不着, 还得额外伺候几套后台服务; CLI 就装在本地, 模型需要时自己跑一条 `--help` 看用法就行, 省上下文 token, 也省维护。更实在的是人和工具的关系: CLI 没有两套口径, 模型在终端里敲出来的命令我一眼就能看懂, 出问题可以原样复跑, 顺手还能写进 shell 脚本和 CI, 不用为了迁就 AI 单独养一层黑盒接口。

最要紧还是安全护栏。靠提示词叮嘱模型别手滑总归靠不住, 真正的限制得直接写进代码里。比如清理构建产物的 `sweep`, 靠 6 类预设的项目锚点防误删, 遇到符号链接直接拒绝, 默认只预览、没传 `--yes` 绝不动手 (6 类内置构建产物预设默认直接删除、可在配置中改为 `action: "trash"`, 自定义 `rules` 默认进回收站, 且启用回收站后失败绝不降级为永久删除)。生成 MongoDB 配置同样不留乱改的口子: `codd` 禁掉了 `deploy.json` 里的手写 `overrides`, 缓存、连接数和 oplog 全由硬件公式算出来, 顺带绑定实例指纹防重名, 落盘前还能用 `--dry-run` 校验一遍。到了 Mac 风扇这边, `fan` 默认守住 `65°C` 保底下限自动提速, root 守护就绪后只经本地 Unix Socket (协议 `v=1` 严格白名单) 免 `sudo` 调速, 实时流和报错都支持 `--json`。

剩下两个工具也是同一个路数: `wake` 把诊断做成严格只读的 `doctor` 探针, 配上 `--json` 和 `--yes` / `--no-wait`, 排查网络唤醒不会顺手改坏配置; `create-clis` 用 `--yes`、`--tier`、`--no-git` 和 `--no-install` 零交互建仓, 碰到非空目录直接拒写, 收尾前自己跑一遍残留与格式检查。全仓 CLI 统一支持结构化 `--json` 输出与错误载荷并由 `lint:cli` 闸门守住; 这套分工思路也收进了仓里的 `.agents/skills/determinism-audit` (本仓用于拆解人机工作流边界的工程审计技能): 能靠确定性程序写死的事, 全部交给 CLI, 概率推理留给 AI。

## 包

- **`create-clis`**: 集合仓生成器, 从本仓骨架快照生成一个独立的新集合仓 (带能力档位、通用词汇与开箱全绿的 CI); 用法见 [README](packages/create-clis/README.zh-CN.md)。
- **`@iyowei/sweep-cli`**: `sweep` 命令行工具, 通用多技术栈工作区清理器 (内置 6 大带锚点校验预设 `node` / `rust` / `python` / `java` / `cpp` / `os-junk` 与自定义 `rules`, 支持零依赖三端回收站、配置 v2 `SWEEP_CONFIG` / 默认 `~/.config/sweep/config.json` 及自动 `init` / `migrate`); 安装、使用、配置与安全防护见 [README](packages/sweep-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/sweep`](packages/sweep/README.zh-CN.md))。
- **`@iyowei/codd-cli`**: `codd` 命令行工具, 面向 Podman (Linux / macOS) 与 Kubernetes (Helm) 的模板化 MongoDB 9.0 部署装配 CLI (带交互式终端向导, 一键导出零命名冲突的上线部署包); 用法见 [README](packages/codd-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/codd`](packages/codd/README.zh-CN.md))。
- **`@iyowei/fan-cli`**: `fan` 命令行工具, 通过 AppleSMC IOKit 查看与手动控制 Apple Silicon / Mac 风扇转速 (默认记住并支持开机及睡眠唤醒自动恢复), 零第三方运行时依赖; 用法见 [README](packages/fan-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/fan`](packages/fan/README.zh-CN.md))。
- **`@iyowei/wake-cli`**: `wake` 命令行工具, 支持本机子网定向 Wake-on-LAN 广播、SSH 中继按序故障转移与就绪轮询, 零第三方运行时依赖; 用法见 [README](packages/wake-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/wake`](packages/wake/README.zh-CN.md))。

## Homebrew 安装 (macOS / Linux)

已公开发布且零运行期依赖的 CLI 工具 (`fan` / `sweep` / `codd` / `wake`) 均已上线官方 Homebrew Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)):

```shell
brew install iyowei/tap/fan     # 仅 macOS
brew install iyowei/tap/sweep   # macOS / Linux
brew install iyowei/tap/codd    # macOS / Linux
brew install iyowei/tap/wake    # macOS / Linux
```

## 一键安装

各 CLI 均支持跨平台一键脚本安装 (**macOS / Linux / Windows**), 无需用户预先安装 Node.js 或 Bun: 脚本优先探测系统 `bun` 或 `node >= 22.18.0`, 未满足时默认下载并校验 (SHA-256) 官方 Bun 至隔离目录 (`~/.local/share/clis/runtime` 或 `%LOCALAPPDATA%\clis\runtime`), 不污染全局环境; 且每个 CLI 均内置 `<cli> update` 在线升级与 `<cli> uninstall` 自卸载 (覆盖 Homebrew / 一键脚本 / 各包管理器, 默认彻底清理本体与配置, 支持 `--dry-run` 预览及 `--keep-config` 等精细保留选项)。

**macOS / Linux (`curl` 或 `wget`)**:

默认仅连接官方源; 无直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设置对应工具前缀环境变量 (`CODD_*` / `CREATE_CLIS_*` / `SWEEP_*` / `FAN_*` / `WAKE_*`):

```shell
# 使用 curl 直接安装单工具 (codd | create-clis | fan | sweep | wake)
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# 或使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.sh \
  | sh

# 或调用根目录统一安装脚本
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/install.sh \
  | sh \
    -s -- \
    --tool codd

# 自定义远程下载地址 (仅使用自建或受信任镜像: 安装产物与校验和同源下载)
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

支持各工具专属前缀环境变量 (`CODD_*` / `CREATE_CLIS_*` / `SWEEP_*` / `FAN_*` / `WAKE_*`), 本地调用亦支持 `-InstallerUrl`、`-BunUrl`、`-Registry`、`-FromTarball`:

```powershell
# 直接安装单工具
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex

# 或通过 CLIS_TOOL 调用统一安装脚本
$env:CLIS_TOOL = "codd"
irm `
  https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 `
  | iex

# 自定义远程下载地址 (仅使用自建或受信任镜像)
$env:CODD_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:CODD_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:CODD_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/codd-cli/install.ps1 `
  | iex
```

## CLI 设计与开发标准

本仓所有 CLI 工具统一遵循以下六项标准:

1. **AI Agent 友好与确定性执行**: 面向人机共用设计, 所有写操作支持非交互参数 (`--yes` / 清单入参 / 确定性旗标) 并在非 TTY 下拒绝挂起; 破坏性或系统级操作默认预览、只读探针或 `--dry-run`, 把防误删、公式校验、权限白名单等安全护栏写死在确定性代码里; 稳定返回明确退出码, 全仓统一支持结构化 `--json` 输出与 `stderr` 错误载荷 (`{ ok: false, error: { code, message } }`, 由 `lint:cli` 闸门物理校验), 并对称配套 `@iyowei/<name>` 可编程 API。
2. **Command Line Interface Guidelines ([clig.dev](https://clig.dev))**: 以人为本的终端排版与交互、严格区分 `stdout` (主数据/JSON) 与 `stderr` (错误/进度指示)、任意位置响应 `-h` / `--help` 并前置常用示例、可操作的高可读错误提示、非 TTY 下自动停用动态动画与交互阻塞。
3. **POSIX 工具约定与 GNU 编码规范**: 统一的短选项 (`-h` / `-V`) 与 `kebab-case` 长选项 (`--help` / `--version` / `--dry-run`)、支持 `--` 终止选项解析、清晰可预期的退出码 (`0` / `1` / `130`)。
4. **`NO_COLOR` ([no-color.org](https://no-color.org))**: 只要检测到非空 `NO_COLOR` (并结合 `TERM=dumb` 与 `stdout`/`stderr` 各自独立的 `isTTY` 判断), 即彻底剥离 ANSI 转义序列; 同时配合 `✓` / `!` / `✗` 文本符号, 不单靠颜色表达关键状态。
5. **XDG Base Directory 规范**: 在 macOS / Linux 下按 `$XDG_CONFIG_HOME` (`~/.config/<tool>/`) 存放各工具独立配置、按 `$XDG_DATA_HOME` (`~/.local/share/clis/runtime`) 隔离私有运行时 (Windows 同步回退至 `%APPDATA%` / `%LOCALAPPDATA%`), 不在家目录根部散落点文件。
6. **12-Factor CLI Apps**: 业务核心放在无副作用的可编程 API 包 (`@iyowei/<name>`), CLI 包 (`@iyowei/<name>-cli`) 仅保留薄壳装配与渲染; 默认输出简洁克制, 坚持明确的覆盖优先级链 (`命令行旗标 > 工具专属环境变量 > 全局套系环境变量 > 持久化配置 > 默认值`)。

## 文档

- [工程技术文档总索引](docs/README.md): 仓库级入口 (集合仓治理、脚手架设计、仓级 ADR 与全部包文档入口);
- [开发指南](docs/development.md): 环境准备、常用命令、双运行时验证、发布链与提交钩子;
- [sweep 文档入口](packages/sweep/docs/README.md): API 契约、产品设计、安全防护总账、转写契约套件与产品 ADR;
- [codd 文档入口](packages/codd/docs/README.md): 公式设计、Podman / Kubernetes 部署运维分册、可视化看板 (`BOARD.html`) 与产品 ADR;
- [fan 文档入口](packages/fan/docs/README.md): AppleSMC 键值契约、API 面设计与 CLI 命令面 ([fan-cli 文档](packages/fan-cli/docs/README.md))。
- [wake 文档入口](packages/wake/docs/README.md): 网络传输设计、架构 ADR 0025 与 CLI 命令面 ([wake-cli 文档](packages/wake-cli/docs/README.md))。
- 仓内工程治理技能 (`.agents/skills/`): 仅面向仓库维护者的确定性研发工作流技能与自测套件 (`determinism-audit` / `extract-shared-package` / `harden-loop` / `perf-loop`), 不随任何 npm 包或 `create-clis` 模板发布, 由独立 CI (`bun run ci:skills` / `skills.yml`) 校验。

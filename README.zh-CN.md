# clis

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](README.md) | **中文**

我自己日常开发写的 CLI 工具集合, 也给 AI Agent 当一套带护栏的确定性执行工具。仓库以 monorepo 方式管理, 每个独立工具默认拆成「可编程 API 主包 (`@iyowei/<name>`) + CLI 薄壳包 (`@iyowei/<name>-cli`)」对称双包, 同时包含公开的 `create-clis` 仓库脚手架。所有的包都在 `packages/` 下, 文档从各自的 `README.md` 看起。

## 为什么是 CLI

最初建这个仓, 只是把平时敲烦了的活攒成几个顺手命令。用 AI 写代码、配环境越久, 越看清一条界线: 大模型擅长推理、拆解和拍方案, 但一碰到删文件、改系统、算配置、控硬件这种必须 100% 确定的活, 概率模型就靠不住。这类操作容不得模型临场发挥, 还是得交给带护栏的确定性工具来执行。

这套做法的实际手感很像拿 AI 给 Apple `osascript` 当自然语言外壳: 不用写一大堆长篇提示词去约束每一步, 也不用给每个工具套一层常驻 MCP Server。把确定性的事写成 CLI, 外面只配一点薄薄的 Skill, 就能把 AI 推到自然语言操控这一层, 实际用下来特别顺手。算起成本也划算: 挂一堆 MCP Server, 每轮对话都要把全套 Tool Schema 塞进上下文, 哪怕这轮根本用不着, 还得额外伺候几套后台服务; CLI 就装在本地, 模型需要时自己跑一条 `--help` 看用法就行, 省上下文 token, 也省维护。更实在的是人和工具的关系: CLI 没有两套口径, 模型在终端里敲出来的命令我一眼就能看懂, 出问题可以原样复跑, 顺手还能写进 shell 脚本和 CI, 不用为了迁就 AI 单独养一层黑盒接口。

最要紧还是安全护栏。靠提示词叮嘱模型别手滑总归靠不住, 真正的限制得直接写进代码里。比如清理构建产物的 `sweep`, 动手前先核对项目锚点, 遇到符号链接直接拒绝, 默认只预览、没传 `--yes` 绝不动手; 就算启用了回收站, 删不动也绝不降级成永久删除。仓里其他工具也是同一个路数: 统一自带原生双语 (`zh` / `en`)、结构化 `--json` 输出和统一报错格式, 底层由 `lint:cli` 闸门守着。能靠代码写死的事, 全交给 CLI, 概率推理留给 AI。

## 包

具体安装方式和用法见各包自己的 README。

- **`create-clis`**: 从本仓骨架一键生成独立集合仓的脚手架, 用法见 [README](packages/create-clis/README.zh-CN.md)。
- **`@iyowei/sweep-cli`**: `sweep` 命令行工具, 按项目锚点清理多技术栈构建产物和缓存, 安装与用法见 [README](packages/sweep-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/sweep`](packages/sweep/README.zh-CN.md))。
- **`@iyowei/codd-cli`**: `codd` 命令行工具, 面向 Podman 和 Kubernetes 的 MongoDB 9.0 部署包生成器, 安装与用法见 [README](packages/codd-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/codd`](packages/codd/README.zh-CN.md))。
- **`@iyowei/fan-cli`**: `fan` 命令行工具, 经 AppleSMC 查看和手动控制 Mac 风扇转速 (支持重启/唤醒后自动恢复), 安装与用法见 [README](packages/fan-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/fan`](packages/fan/README.zh-CN.md))。
- **`@iyowei/wake-cli`**: `wake` 命令行工具, 支持本机子网 Wake-on-LAN 唤醒与 SSH 中继故障转移, 安装与用法见 [README](packages/wake-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/wake`](packages/wake/README.zh-CN.md))。
- **`@iyowei/rim-cli`**: `rim` 命令行工具, 开箱即用的全链路网站体检与上线门禁 (协议、安全与 TLS、Lighthouse 性能、冒烟/死链/无障碍、受控压测), 安装与用法见 [README](packages/rim-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/rim`](packages/rim/README.zh-CN.md))。
- **`@iyowei/doze-cli`**: `doze` 跨平台 SSH 远程休眠与睡眠锁诊断命令行工具 (Windows / Linux / macOS; 当前 `0.1.0`, `private: true` 待首发), 安装与用法见 [README](packages/doze-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/doze`](packages/doze/README.zh-CN.md))。
- **`@iyowei/watermark-cli`**: 命令行图片水印工具 (基于 libvips 的高性能贴图), 安装与用法见 [README](packages/watermark-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/watermark`](packages/watermark/README.zh-CN.md))。
- **`@iyowei/redd-cli`**: `redd` 命令行工具, 面向 Podman 和 Kubernetes 的模板化 Redis 8 部署装配器, 安装与用法见 [README](packages/redd-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/redd`](packages/redd/README.zh-CN.md))。
- **`@iyowei/rig-cli`**: `rig` 命令行工具, 服务端工程与容器就绪度门禁 (12-Factor / 容器 / 编排 / 技术栈) (当前 `0.1.0`, `private: true` 待首发), 安装与用法见 [README](packages/rig-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/rig`](packages/rig/README.zh-CN.md))。
- **`@iyowei/reel-cli`**: `reel` 命令行工具, 高清终端演示视频与 GIF 渲染器 (VHS / 1080P / 居中浮窗) (当前 `0.1.0`, `private: true` 待首发), 安装与用法见 [README](packages/reel-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/reel`](packages/reel/README.zh-CN.md))。
- **`@iyowei/slim-cli`**: `slim` 命令行工具, 默认 100% 数学无损的图片压缩工具 (PNG / JPEG / AVIF / WebP) (当前 `0.1.0`, `private: true` 待首发), 安装与用法见 [README](packages/slim-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/slim`](packages/slim/README.zh-CN.md))。
- **`@iyowei/taut-cli`**: `taut` 命令行工具, 代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净) (当前 `0.1.0`, `private: true` 待首发), 安装与用法见 [README](packages/taut-cli/README.zh-CN.md) (可编程 API 见 [`@iyowei/taut`](packages/taut/README.zh-CN.md))。
- **`m3f`** (纯 Rust, `packages/m3f`, `publish = false`): 确定性 3MF / FDM 切片工程审计、物理闭式求解与打印前置体检 CLI (`#![forbid(unsafe_code)]`, 零 Python / `lib3mf` 运行时依赖, 可选 Stage-2 Bambu Studio CLI 真切与配置往返审计), 安装与用法见 [README](packages/m3f/README.zh-CN.md)。
- **`msh`**: `msh` 纯 Rust 原生命令行工具, 纯 Rust 3D 网格修复、流形体检、BVH 碰撞与逆向扫描计量 CLI (当前 `0.1.0`, `publish = false` 待首发), 安装与用法见 [README](packages/msh/README.zh-CN.md)。
- **`mech`**: `mech` 纯 Rust 原生命令行工具, 纯 Rust 机械公差蒙特卡洛、运动学、保持力与截面 FEA CLI (当前 `0.1.0`, `publish = false` 待首发), 安装与用法见 [README](packages/mech/README.zh-CN.md)。

## 写工具时守的几条规矩

仓里这些工具写久了, 自己也攒了几条不想破的底线:

1. **给人用, 也给 AI 用**: 写操作都留了非交互参数 (如 `--yes`), 没终端交互直接报错退出而不是卡死; 危险动作默认先预览或 `--dry-run`, 护栏写死在代码里; 输出和报错统一支持 `--json` (`{ ok: false, error: { code, message } }`), 背后再配一套同名的 `@iyowei/<name>` 可编程 API。
2. **按 [clig.dev](https://clig.dev) 的直觉来**: `stdout` 只放主数据, 进度和报错全走 `stderr`; 任何命令都能随时 `-h` / `--help` 看真实示例; 报错要说清原因和下一步怎么改。
3. **守老规矩 (POSIX / GNU)**: 常见短旗标 (`-h` / `-V`), 长选项统一用 `kebab-case`, 支持 `--` 结束选项解析, 退出码老老实实用 `0` / `1` / `130`。
4. **尊重 `NO_COLOR` ([no-color.org](https://no-color.org))**: 设了 `NO_COLOR`、遇到 `TERM=dumb` 或输出被重定向时, 把 ANSI 颜色剥干净; 关键状态同时配 `✓` / `!` / `✗`, 不靠颜色硬撑。
5. **别弄脏家目录 (XDG)**: 配置收进 `~/.config/<tool>/`, 私有运行时收进 `~/.local/share/clis/runtime` (Windows 走 `%APPDATA%` / `%LOCALAPPDATA%`), 不在 `~` 根目录散落点文件。
6. **核心逻辑和壳分开 (12-Factor CLI)**: 干活的代码留在无副作用的 API 包 (`@iyowei/<name>`), CLI 包 (`@iyowei/<name>-cli`) 只做参数解析和终端输出; 默认输出克制不啰嗦, 配置优先级固定为「命令行旗标 > 工具环境变量 > `CLIS_*` > 配置文件 > 默认值」。

## 文档

- [工程技术文档总索引](docs/README.md): 仓库治理、脚手架设计和所有文档的入口
- [开发指南](docs/development.md): 本地环境、常用命令、双运行时验证和发布流程

单个工具的设计文档和决策记录都跟着包走, 在各自的 `packages/<pkg>/docs/` 下, 也可以从上面的总索引直接进。

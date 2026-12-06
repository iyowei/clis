# @iyowei/fan-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/fan-cli)](https://www.npmjs.com/package/@iyowei/fan-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/fan-cli)](https://www.npmjs.com/package/@iyowei/fan-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Ffan-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/fan-cli/README.md) | **中文**

用于查看与控制 Apple Silicon / Mac 风扇转速的命令行工具 (`fan`), 直接通过 AppleSMC IOKit 读写风扇键, 零第三方运行时依赖。**无需安装 Macs Fan Control 等第三方 GUI 软件**, 只需直接执行 `fan set 3000`、`fan max` 或 `fan auto` 即可设置并恢复系统风扇转速。调速操作**默认持久化保存** (`--once` 可临时生效不保存) 并自动确保内置守护服务就绪: **`fan set` 与 `fan min` 默认作为「保底下限」(平时不低于设定阈值, 芯片升温需要更快风量时自动提速, 降温后回落; 传 `--fixed` 可锁死恒定转速), 无外接屏合盖或进入睡眠时自动交还系统 `auto` 停转 (外接显示器合盖办公保留转速), 开盖/唤醒与开机重启后自动恢复**。

本 CLI 是套在 API 主包 [`@iyowei/fan`](https://www.npmjs.com/package/@iyowei/fan) 外层的参数解析与终端渲染薄壳。若需在脚本或自动化中编程调用, 请直接使用 `@iyowei/fan`。

![fan-cli 演示](https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/docs/assets/demo.gif)

> **核心术语速览**:
>
> - **AppleSMC**: Mac 主板上负责传感器与风扇控制的硬件控制器 (仅 macOS 可用)。
> - **LaunchDaemon**: macOS 系统级后台守护进程 (`com.iyowei.fan`), 负责开机与睡眠/开盖后恢复预设转速。
> - **积极散热 (`auto` + 保底) vs `--fixed`**: 默认 `fan auto`、`fan set` 与 `fan min` 共享同一套**偏积极的默认散热策略** (`45°C` 开始线性提速、`63°C` 即达满速; `auto` 降温至 `起始温度 - 3°C` 自动释放停转)。如果觉得默认风扇偏积极/偏响, 随时可用 `fan boost <起始温度> [满速温度]` 或 `fan boost <起始..满速>` 自行调整 (如 `fan boost 55 80`, 可调范围: 起始温度 `30–85°C`、满速温度 `35–95°C`, 间隔 `>= 5°C`); 加上 `--fixed` 则锁死恒定转速。

## 运行要求

- **双运行时与装包差异**: Homebrew、`install.sh` 一键脚本、仓内 `bin/fan` 启动器与 `bunx @iyowei/fan-cli` 均可在纯 Bun 或纯 Node.js (`>= 22.18.0`) 环境下直接运行 (`bunx` 直接由 Bun 执行入口, 不经 OS shebang); 而 `npx` 以及 `npm install -g` / `bun install -g` 全局装包生成的符号链接指向 `bin/fan.mjs` (`#!/usr/bin/env node`), 需由 OS 内核先拉起宿主 `node` (`engines.node >= 22.18.0`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 的 Mac 请用「1. Homebrew」、「2. 一键脚本安装」、「3. `bunx`」或「5. 本地源码运行」。
- **宿主机**: 仅限 macOS (`package.json` 声明 `"os": ["darwin"]`, Linux / Windows 下包管理器直接以 `EBADPLATFORM` 拒装, `packages/fan-cli/install.ps1` 零外网拒装)。面向具备 AppleSMC (`IOKit`) 的 `arm64` / `x86_64` Mac, 内置原生 Universal Mach-O 助手 (`assets/bin/fan-helper`), **零 Python 与 Xcode Command Line Tools 依赖**; `status`、无参 `boost` 与 `persist status` 只读无需 `sudo`, 首次持久化写入 (`set` / `max` / `min` / `auto` / `boost <range|default>`) 或 `persist install` 仅通过 1 次 `/usr/bin/sudo` 启用常驻 root `LaunchDaemon` (从旧版 Python 守护升级时 `fan update` 或 `fan persist sync` 会自动无损切换并清理旧脚本), 守护就绪后后续 `set` / `max` / `min` / `auto` / `boost` / `--once` / `apply` 全部经受控本地 Unix Socket (`/Library/Application Support/iyowei-fan/fan.sock`, 仅放行边界校验后的白名单调速指令, 双向属主与 `getpeereid` 认证) 免重复 `sudo` 执行 (未装守护或 IPC 不可达时按需回退 `/usr/bin/sudo`)。
- **零第三方运行时依赖**。

## 安装

### 1. Homebrew (macOS 推荐)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并生成免 Node 启动入口:

```shell
brew install iyowei/tap/fan
```

### 2. 一键脚本安装 (macOS, 无需预装 Node / Bun)

自动探测本机 `bun` 或 `node >= 22.18.0`; 若均未安装, 默认下载校验后装入 `~/.local/share/clis/runtime` 隔离私有 Bun (不污染全局环境) 并生成无需 Node 的 `~/.local/bin/fan` 启动入口。外网脚本通过仓内 [install.sh](https://github.com/iyowei/clis/blob/main/packages/fan-cli/install.sh) 转发至仓根主安装器 (`--installer-url` 指定主安装器镜像); 无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `FAN_INSTALLER_URL` / `FAN_BUN_URL` / `FAN_REGISTRY`:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/fan-cli/install.sh \
  | sh \
    -s -- \
    --installer-url \
      https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.sh \
    --bun-url \
      https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download \
    --registry \
      https://registry.npmmirror.com
```

### 3. 免安装体验

```shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx @iyowei/fan-cli

# 使用 node (需宿主具备 node >= 22.18.0)
npx @iyowei/fan-cli
```

### 4. 全局安装 (npm / bun)

> **注意**: 通过 `npm install -g` 或 `bun install -g` 全局装包生成的软链指向 `bin/fan.mjs` (`#!/usr/bin/env node`), 需宿主 `PATH` 中有 `node` (`>= 22.18.0`); 纯 Bun 无 Node 的 Mac 请使用上方 Homebrew 或一键脚本安装。此外, 执行持久化 `fan set` / `fan max` / `fan min` / `fan auto` / `fan boost` 时会自动安装并同步 `LaunchDaemon`, 下方 `fan persist install` 仅用于提前安装或手动修复守护服务。

```shell
# 注意: npm / bun install -g 产生的全局入口依赖 node 引导 (bin/fan.mjs shebang)
npm install -g @iyowei/fan-cli
bun install -g @iyowei/fan-cli

# 可选: 预先安装或修复开机及睡眠唤醒恢复守护 (LaunchDaemon)
fan persist install
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

```shell
cd "<克隆位置>/clis"
bun install && bun run build

chmod +x packages/fan-cli/bin/fan packages/fan-cli/bin/fan.mjs
ln -sf "$PWD/packages/fan-cli/bin/fan" ~/.local/bin/fan
```

## 用法

```shell
# 查看所有风扇当前转速、目标转速、可用区间与模式
fan
fan status

# 每 1 秒原地持续刷新状态面板 (支持 0.1–3600 秒如 `1` 或 `1s`, Ctrl+C 退出; 管道自动降级单行流, 加 `--json` 输出逐行 NDJSON)
fan status -w 1

# 以 JSON 格式输出状态 (全局支持全部子命令与结构化报错)
fan status --json

# 设定转速保底下限并默认持久化记住 (支持 3000 / 3000rpm 或 60%; 0% 仍为最低起转而非停转)
fan set 3000
fan set 60%
fan set --fan 0 60%
fan min

# 可选: 锁定恒定转速, 不随温度自动提速
fan set 3000 --fixed

# 开启全速模式或自动温控 (低负载可降至 0 RPM 停转; 默认 45°C->63°C 散热很积极, 可用 fan boost 自调)
fan max
fan auto

# 查看或调整积极散热曲线 (默认 45->63°C 较积极; 可调范围: 起始温度 30–85°C, 满速温度 35–95°C, 间隔 >=5°C)
fan boost
fan boost 50        # 仅改起始温度 (保留当前满速温度)
fan boost 55 80     # 想更安静可调高起始与满速温度
fan boost 55..80    # 同上, 区间写法
fan boost default   # 恢复默认 45->63°C (或 fan boost reset)

# 仅本次生效 (固定转速无高温提速), 不改写持久化配置 (唤醒前不会被守护覆写)
fan set 50% --once
fan max --no-save

# 立即应用已记住的配置, 或管理开机/唤醒恢复守护 (查看系统路径与曲线说明可运行 fan set --help / fan persist --help)
fan apply
fan persist status
fan persist install
fan persist sync
fan persist uninstall

# 彻底卸载 fan (默认一并卸 CLI 本体、后台守护、状态文件与 ~/.config/fan; 支持预览与按需保留)
fan uninstall --dry-run
fan uninstall
fan uninstall --keep-daemon --keep-config  # 仅换装安装渠道时保留守护与偏好 (免 sudo)

# 查看或设置显示语言 (默认 system 自动跟随 macOS 系统语言, 支持自定义固定为 en 或 zh)
fan lang
fan lang en
fan lang zh
fan lang system
fan status --lang en

# 查看版本 / 帮助或自更新 (全局态原地升级并自动同步已装守护; 源码软链态自动卸载软链并重装全局最新版)
fan --version
fan --help
fan update --check
fan update
```

> **中英双语支持**: `fan` 默认按操作系统首选语言自动展示 (`system`), 也支持通过 `fan lang <system|en|zh>` 独立持久化语言偏好 (`~/.config/fan/lang.json`), 或通过 `--lang <system|en|zh>`、`FAN_LANG`、`CLIS_LANG` 单次覆盖。

> **说明**: 使用本工具无需安装 `Macs Fan Control` 等第三方风扇软件; 只需直接执行 `fan set 3000`、`fan set 60%`、`fan max`、`fan auto` 或 `fan boost 55 80` 即可改写并默认持久化系统风扇设定。执行持久化 `set` / `max` / `min` / `auto` / `boost` 时会自动确保内置 `LaunchDaemon` (`com.iyowei.fan`) 已安装并同步至最新原生助手 (`fan-helper`) 与 plist: `auto`、`set` 与 `min` 共享同一套**偏积极的默认线性散热曲线** (`45°C` 起提速、`63°C` 满速; 如果偏好更安静, 可随时经 `fan boost <起始温度> [满速温度]` / `start..full` / `default` 自行调整, 可调范围: 起始温度 `30–85°C`、满速温度 `35–95°C`、间隔 `>= 5°C`, 降温后保底模式回落至下限、`auto` 降至 `起始温度 - 3°C` 释放回 macOS 停转), 无外接屏合盖、系统睡眠及无用户活跃的后台 `DarkWake` 期间自动将风扇切回 `auto` 停转 (外接显示器合盖桌面模式与亮屏会话空闲息屏均保留转速), 开机与唤醒/开盖时按 `state.json` 恢复, 且自动识别并避让 `--once` 临时设定。如果本机之前装过并仍在后台运行第三方固定预设, 先退出对应软件即可避免冲突覆写。

> **--json 输出与 `--` 参数约定**:
>
> - **成功 (`stdout`, 退出码 `0`)**: `status`、`apply` 与变更命令 (`set` / `max` / `min` / `auto` / `boost <range|default>`) 直接输出 `FanStatusReport` (`fans` / `hotspotTempC` / `macsFanControlRunning` / `warnings` / `persisted`; 其中 `set` / `max` / `min` / `auto` / `boost <range|default>` 另带 `didPersist` 与可选 `daemonAction` / `daemonMigratedFromLegacy`), 无参 `fan boost --json` 输出 `{ boostTempC, defaultBoostTempC, isDefault, minTempC, maxTempC, fullTempC, defaultFullTempC, minFullTempC, maxFullTempC, minSpanC, autoReleaseTempC, hotspotTempC?, persisted, fans, warnings }`, `-w --json` 按行输出 `{ timestamp, ...FanStatusReport }` NDJSON 流; `persist` 直接输出 `PersistDaemonStatus` (`installed` / `running` / `label` / `plistPath` / `daemonScriptPath` / `statePath` / `socketPath` / `ipcReady` / `logPath` / `state` 及可选 `stateError`; `persist sync --json` 额外包含 `action`); 工具与元命令 (`lang` / `update` / `uninstall` / `-V` / `--help`) 返回 `{ ok: true, ... }` (`update --json` 在触发守护同步时附带 `daemonSync`)。
> - **失败 (`stderr`, 退出码 `1`)**: 统一输出 `{ ok: false, error: { code, message, hint? } }`。
> - **`--` 结束选项解析**: 支持标准 POSIX `--` 将后续 token 作为位置参数处理 (如 `fan set -- 3000`); 源码态试跑建议通过 `./packages/fan-cli/bin/fan` 调用, 以免直接 `bun src/cli.ts --` 时首个 `--` 被 Bun 自身消费。

## 退出码

- `0`: 成功 (`status` / `set` / `max` / `min` / `auto` / `boost` / `apply` / `persist` / `lang` / `update` / `uninstall` / `--version` / `--help`)
- `1`: 失败 (参数非法、非 macOS 平台、SMC/守护异常或 `sudo` 提权被拒)

## 遵循的社区最佳实践

`fan` 遵循以下六项 CLI 规范:

- **AI Agent 友好与确定性执行**: 读状态、`boost`、实时监控与报错全链路支持结构化 `--json` (含 `-w --json` NDJSON 流与统一错误 JSON); `auto` 与保底模式默认共享 `45°C -> 63°C` 线性积极散热曲线防过热; root 守护就绪后经本地 Unix Socket IPC (协议 `v=1` 严格白名单) 免 `sudo` 非交互执行, 配合 `@iyowei/fan` 可编程 API 保持行为一致。
- **[clig.dev](https://clig.dev)**: `stdout`/`stderr` 分流、支持子命令专项 `--help` (`fan set --help` / `fan persist --help`)、面向误操作的纠错引导, 以及全局一致的 `--json` (含 `-w --json` NDJSON 流与 JSON 错误输出)。
- **POSIX & GNU 规范**: 标准 `-h` / `--help`、`-V` / `--version`、`kebab-case` 长旗标 (`--no-save` / `--fixed`) 与稳定 `0` / `1` 退出码。
- **[`NO_COLOR`](https://no-color.org)**: 非空 `NO_COLOR` 自动关闭 ANSI 着色 (`TERM=dumb` 或非 TTY 一并关闭原地重绘与全部 ANSI 转义), 纯文本与着色版字符骨架逐字等价。
- **XDG Base Directory**: 语言偏好存于 `$XDG_CONFIG_HOME/fan/lang.json` (`~/.config/fan/lang.json`), 独立运行时隔离于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 在 [`@iyowei/fan`](https://www.npmjs.com/package/@iyowei/fan) API 主包外保持 CLI 薄壳职责, 默认输出克制, 优先级链清晰 (`--lang` > `FAN_LANG` > `CLIS_LANG` > `lang.json` > 系统语言)。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [CLI 包文档与命令面契约](https://github.com/iyowei/clis/blob/main/packages/fan-cli/docs/README.md)
- [API 主包 (`@iyowei/fan`)](https://github.com/iyowei/clis/blob/main/packages/fan/README.zh-CN.md)
- [仓库文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

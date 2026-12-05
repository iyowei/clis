# @iyowei/sweep-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/sweep-cli)](https://www.npmjs.com/package/@iyowei/sweep-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/sweep-cli)](https://www.npmjs.com/package/@iyowei/sweep-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fsweep-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/README.md) | **中文**

通用工作区级多技术栈清理工具 (`sweep`): 一次扫描多个工作区根目录, 统一识别 Node.js、Rust、Python、Java、C/C++ 构建与依赖产物、系统元数据垃圾文件以及你的自定义规则, 先预览体积与动作, 确认后再安全移入回收站或批量删除。

本 CLI 是套在 API 主包 [`@iyowei/sweep`](https://www.npmjs.com/package/@iyowei/sweep) 外面的渲染与交互薄壳。若需在自己的脚本、编辑器插件或自动化流程中编程调用, 请直接使用 `@iyowei/sweep`。

## 运行要求

- **双运行时**: 有 Bun 优先走 Bun, 否则回退 Node.js (`>= 22.18.0`, 行为一致, Bun 启动更快; 见 [ADR 0006](https://github.com/iyowei/clis/blob/main/docs/adrs/0006-dual-runtime-bun-first.md))。
- **零第三方运行时依赖**: 仅使用 `node:` / `bun:` 运行时内置能力, 含三端回收站通道在内无任何外部依赖或预编译二进制 (见 [ADR 0003](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0003-zero-runtime-deps.md) 与 [ADR 0023](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0023-zero-dep-cross-platform-trash.md))。
- **跨平台**: 支持 macOS、Linux 与 Windows (见 [ADR 0007](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0007-platform-portability.md))。三端回收站路径已由 CI 跨平台矩阵 (`macos-latest` / `ubuntu-latest` / `windows-latest`) 的 `trash-platform.test.ts` 持续真机实测验证。

## 安装

### 1. Homebrew (macOS / Linux)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时:

```shell
brew install iyowei/tap/sweep
```

### 2. 一键脚本安装 (无需预装 Node / Bun)

自动探测系统 `bun` 或 `node >= 22.18.0`; 若均缺失则自动安装隔离私有 Bun。无法直连海外网络时可显式传 `--installer-url`、`--bun-url`、`--registry`、`--from-tarball`, 或设环境变量 `SWEEP_INSTALLER_URL` / `SWEEP_BUN_URL` / `SWEEP_REGISTRY`:

**macOS / Linux**:

```shell
# 使用 curl
curl \
  -fsSL \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
  | sh

# 使用 wget
wget \
  -qO- \
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
  | sh

# 自定义远程下载地址
curl \
  -fsSL \
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.sh \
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
  https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.ps1 `
  | iex

# 自定义远程下载地址
$env:SWEEP_INSTALLER_URL = "https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
$env:SWEEP_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:SWEEP_REGISTRY = "https://registry.npmmirror.com"
irm `
  https://mirror.example.com/https://raw.githubusercontent.com/iyowei/clis/main/packages/sweep-cli/install.ps1 `
  | iex
```

### 3. 免安装体验

```shell
# 使用 bun
bunx @iyowei/sweep-cli

# 使用 node
npx @iyowei/sweep-cli
```

### 4. 全局安装 (npm / bun)

```shell
npm install -g @iyowei/sweep-cli
bun install -g @iyowei/sweep-cli
```

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)

**macOS / Linux**:

```shell
cd "<克隆位置>/clis"
bun install && bun run build
chmod +x packages/sweep-cli/bin/sweep packages/sweep-cli/bin/sweep.mjs
ln -sf "$PWD/packages/sweep-cli/bin/sweep" ~/.local/bin/sweep
```

也可在 shell 配置中设置化名:

```shell
alias sweep="/path/to/clis/packages/sweep-cli/bin/sweep"
```

**Windows** (PowerShell):

```powershell
# 先用 bun 构建一次 (bun install && bun run build), 再把 bin 目录加入用户 PATH
$bin = "$env:USERPROFILE\tools\clis\packages\sweep-cli\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
```

- 源码启动器 (`bin/sweep` / `bin/sweep.cmd`) 会优先选用 Bun; 仅安装 Node.js (`>= 22.18.0`) 时需先执行 `bun install && bun run build` 以产出已构建产物。

## 使用

```shell
# 预览: 扫描配置根下的目标并展示体积与生效动作, 零副作用
sweep

# 复核无误后执行清理 (按配置走回收站或永久删除)
sweep --yes

# 连同「疑似安装树」一并纳入清理批 (默认跳过; 不放宽任何安全闸)
sweep --yes --force

# 按目录名临时追加排除 (可重复, 与配置合并)
sweep --exclude my-kits --exclude archive

# 仅清理命中白名单目录名的项目 (可重复, 与配置合并)
sweep --include my-workspace

# 交互式向导: 引导生成 v2 配置文件
sweep init

# 一键写入完整最佳实践 v2 配置 (含全部 6 大预设与默认安全护栏)
sweep init --default

# 无损迁移旧版 v1 配置到 v2 (写盘前强制自动备份原配置)
sweep migrate

# 查看本次实际生效的配置来源、路径与文件状态
sweep config

# 显式指定配置文件路径 (优先于 SWEEP_CONFIG)
sweep --config /abs/path/to/config.json

# 查看或持久化设置显示语言 (system | en | zh, 默认 system 自动跟随系统语言)
sweep lang
sweep lang en
sweep --lang en

# 查看版本 / 完整帮助
sweep --version
sweep --help
```

> 另提供 `sweep update` (`--check`) 自更新与 `sweep uninstall` (`--dry-run` / `--keep-config` / `-y` / `--json`) 彻底自卸载子命令 (覆盖 Homebrew、一键脚本与各包管理器)。显示语言默认 `system` 自动跟随操作系统语言, 支持通过 `sweep lang <system|en|zh>` 独立持久化 (`~/.config/sweep/lang.json` / `%APPDATA%\sweep\lang.json`) 或经 `--lang`、`SWEEP_LANG`、`CLIS_LANG` 覆盖。

交互终端下顶栏尾部会标注当前实际运行时 (如 `bun 1.4.5`); 非 TTY、设置 `NO_COLOR` 或 `TERM=dumb` 时自动降级为无着色纯文本。

## 退出码

- `0`: 成功 (预览、空结果、`init`、`migrate`、`config`、`lang`、`update`、`uninstall`、`--version`、`--help`)。
- `1`: 失败 (删除或回收站失败、整批中止、安全闸整批拒绝、存在跳过或未尝试条目、无配置非 TTY 拒绝执行、配置损坏或无法无损迁移、参数错误)。
- `130`: 扫描或清理阶段被用户取消 (`Ctrl+C` / `SIGINT`; `--json` 模式下向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }`)。

## 配置 (v2)

配置路径三级优先级: `--config <path>` > 环境变量 `SWEEP_CONFIG` > 平台默认路径:

- **macOS / Linux**: `$XDG_CONFIG_HOME/sweep/config.json` (`$XDG_CONFIG_HOME` 须为绝对路径; 缺省 `~/.config/sweep/config.json`)
- **Windows**: `%APPDATA%\sweep\config.json` (未设时回退 `%USERPROFILE%\AppData\Roaming\sweep\config.json`)

```json
{
  "version": 2,
  "roots": ["/Users/you/workspace"],
  "presets": {
    "node": {},
    "rust": {},
    "python": {},
    "java": {},
    "cpp": {},
    "os-junk": {}
  },
  "rules": [
    {
      "name": "stale-logs",
      "kind": "file",
      "match": "*.log",
      "olderThanDays": 14
    }
  ]
}
```

### 核心配置规范 ([ADR 0022](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0022-config-v2-presets-and-rules.md))

- **`roots`**: 扫描根目录列表 (按真实路径去重, 硬拒 `/`、`C:\`、`\`、`\\srv\share\`、`\\?\UNC\...` 等文件系统根)。省略 `roots` 时缺省取 `[realpath(os.homedir())]`; 显式写出 `"roots": []` 一律硬报错拒绝 (`CONFIG_CORRUPT_SHAPE`), 防止静默空扫。执行清理要求每个根及其完整祖先链不含任何符号链接 (包括 macOS 的 `/tmp`、`/var`)。
- **32 项三端家目录默认安全护栏 (`DEFAULT_EXCLUDE`)**: 省略 `exclude` 时自动启用 32 项跨平台默认排除, 覆盖包管理器与版本管理器 (`.bun` / `.npm` / `.pnpm-store` / `.yarn` / `.nvm` / `nvm` / `.fnm` / `.volta` / `.asdf` / `.n`)、编辑器扩展 (`.vscode` / `.vscode-insiders` / `.vscode-server` / `.cursor` / `.antigravity`)、系统与应用数据根 (`Library` / `.local` / `.config` / `.cache` / `.claude`)、三端回收站本体 (`.Trash` / `Trash` / `$Recycle.Bin`)、Windows 应用根 (`AppData` / `scoop`) 以及各语言全局工具链缓存 (`.cargo` / `.rustup` / `.m2` / `.gradle` / `.conda` / `.pyenv` / `.uv`)。显式写出 `exclude` (含 `[]`) 即由用户列表接管。
- **6 大内置预设 (`presets`) 与强制项目锚定**:
  - **键存在即激活**, **严禁出现 `enabled` 字段** (`CONFIG_CORRUPT_SHAPE`), 未知预设键直接报错拒绝。预设默认动作为 `"delete"`, 可局部覆写 `"action": "trash" | "delete"`; 局部 `exclude` / `include` 仅在全局护栏之上进一步收紧。
  - `node`: 清理 `node_modules` 目录, 强制校验同级 `package.json` 锚点及安装树语义分类。
  - `rust`: 清理 `target` 目录, 强制校验同级 `Cargo.toml`。
  - `python`: 清理 `.venv` / `venv` (强制校验同级 `pyproject.toml` / `requirements.txt` 或内含 `pyvenv.cfg`), 以及固有缓存 `__pycache__`、`.pytest_cache`、`.mypy_cache`、`.ruff_cache`。
  - `java`: Maven `target` (校验同级 `pom.xml`) 与 Gradle `.gradle` / `build` (校验同级 `build.gradle*` 或 `settings.gradle*`)。家目录本体 `~/.gradle` 受 `DEFAULT_EXCLUDE` 严格保护, 仅当 `java` 激活且位于真实项目目录下 (含 Gradle 锚点且未被用户显式排除) 时才清理项目级 `.gradle`。
  - `cpp`: 清理 `build` / `cmake-build-*`, 强制校验同级 `CMakeLists.txt` 或内含 `CMakeCache.txt`。
  - `os-junk`: 仅匹配普通文件 `.DS_Store`、`Thumbs.db`、`ehthumbs.db`、`ehthumbs_vista.db`, **严禁纳入** `desktop.ini`、`.directory` 与 `._*`。
- **自定义规则 (`rules`)**:
  - 支持 `name`、`kind` (`"file" | "dir" | "any"`)、`match` (精确名或简单 `*`/`?` 通配, 硬拒绝空串、`.`、`..`、`.git`、`*`、`**`、纯通配符、路径分隔符与控制字符)、`action?` (**缺省强制为 `"trash"`**)、`olderThanDays?` (按 `lstat.mtimeMs` 判定保留天数) 及可选局部 `exclude` / `include`。
  - 同一真实路径同时命中多条预设或规则时按保守策略去重: **`"trash"` 永远优先于 `"delete"`**。

### 自动初始化、无损迁移与结构化摘要展示 ([ADR 0024](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0024-cli-init-migrate-and-summary-display.md))

- **首次运行且新旧位置均无配置**:
  - **TTY**: 自动拉起 `sweep init` 交互式向导; 向导写盘当轮即使带 `--yes` 也**强制仅预览**, 绝不直接清理。
  - **非 TTY**: **严禁阻塞等待, 严禁回退盲扫家目录或 `cwd`, 严禁接受 `--yes` 执行**, 直接报错退出码 `1` 并指引运行 `sweep init`、`sweep init --default` 或 `--config <path>`。
- **`sweep init --default`**: 按完整最佳实践生成默认 v2 配置 (默认根 `~`、全部 6 大预设含 `os-junk`、默认安全护栏); 仍强制校验配置路径无符号链接, 非 TTY 下已有配置时拒绝静默覆盖并返回退出码 `1`。
- **无损自动迁移 (`sweep migrate` 或主流程自动触发)**:
  - 新默认路径不存在而旧路径 (`sweep-node-modules/config.json`) 存在, 或既有配置 `version < 2` (含省略 `version` 的 v1) 时自动探测并触发迁移。
  - **写前必备份**: 落盘前必在源配置目录创建 `<源文件名>.YYYYMMDD_HHMMSS.modified` 并经临时文件原子替换, 备份失败立即中止。
  - **严禁越权扩删**: v1 严格等价映射为 `presets: { node: {} }`, 绝不替用户悄悄激活新版预设 (`rust` / `python` / `java` / `cpp` / `os-junk`), 仅输出一行中性提示告知新增可用预设。
  - TTY 展示迁移摘要并请用户确认; 非 TTY 仅在 100% 无损等价升版时自动备份落盘并输出 info 日志继续, 含未知字段、高版本或结构损坏时直接报错退出码 `1`。
- **结构化配置摘要 (严禁原始 JSON 刷屏)**:
  - `init`、`init --default`、`migrate` 落盘后不打印原始 JSON 全文, 统一复用 `▍ SWEEP` 视觉模板输出配置路径、扫描根、激活预设 (`[DELETE]` / `[TRASH]`)、自定义规则 (含保留天数)、全局排除计数, 以及适配当前平台的快捷查看/编辑指令 (`sweep config` / `cat` / `Get-Content` / `${EDITOR:-vi}` / `open -e` / `notepad`)。

## 安全防护与零依赖三端回收站

> 这套工具的性格, 一句话: 看不准的时候, 默认不删。

- **默认只预览**: 必须显式传入 `--yes` 才执行清理; `--force` 仅放行疑似安装树, 不放宽安全闸不变量也不放行跨设备目标。
- **零依赖三端回收站, 失败绝不降级永久删除 ([ADR 0023](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/adrs/0023-zero-dep-cross-platform-trash.md))**:
  - **macOS**: 优先调用系统绝对路径 `/usr/bin/trash -s <path>`; 缺失时降级 `/usr/bin/osascript` 通过 `on run argv` 传参通知 Finder (严禁字符串插值防注入)。
  - **Linux**: 纯 TypeScript 实现 Freedesktop XDG Trash 1.0 (`$XDG_DATA_HOME/Trash` 或 `~/.local/share/Trash`, `wx` 独占创建 `.trashinfo` 防并发碰撞并按 `.2`/`.3` 避让重名, 原子 `rename` 移入 `files/`, 跨挂载点 `EXDEV` 时依规范回退 `$topdir/.Trash/$uid` / `$topdir/.Trash-$uid`, 仍失败则清理占位且绝不跨盘复制再删)。
  - **Windows**: 前置拦截长度 `>= 260` 字符路径 (`WIN32_TRASH_MAX_PATH`), 递归剥离只读属性后经系统绝对路径 `powershell.exe -NoProfile -NonInteractive` 调用 `Microsoft.VisualBasic.FileIO.FileSystem`, 通过环境变量传参防注入。
  - **铁律红线**: 任一平台回收站失败时原文件 100% 保持不动, 记入失败桶 `TRASH_FAILED` (`partialRisk: false`) 且 CLI 退出码为 `1`, **严禁在任何分支静默降级为 `fs.rm`**。
- **泛化五不变量安全闸与删前逐级复核**: 拦截非法末段 (空段 / `.` / `..` / 全平台大小写无关 `.git` 与 worktree 文件及祖先段 / `*` / 尾斜杠 / Win32 NTFS 尾点尾空格与 ADS `:`)、越出根范围、文件系统根与家目录本体、符号链接根锚点链及重复 realpath; 任一目标被拒即整批零清理; 执行每条清理前自根向下逐级 `lstat` 复核防中途替换。
- **统一输出净化**: 所有磁盘路径、目录名与自定义规则名在渲染前统一经过单源净化管线 (`sanitizeLine` / `sanitizeOutputLine`), 防止控制字符与换行伪造。

完整安全模型与残余风险账目见 [安全防护保障](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/designs/safety-guardrails.md)。

## 遵循的社区最佳实践

`sweep` 遵循以下六项 CLI 规范:

- **AI Agent 友好与确定性执行**: 6 类预设均校验项目锚点防误删并拒绝符号链接, 默认预览且须显式传 `--yes` 才执行清理; 规则默认移入回收站且失败绝不降级永久删除; 支持结构化 `--json` 输出与错误载荷, 配合明确退出码与 `@iyowei/sweep` 可编程 API, 把防误删护栏写死在代码中。
- **[clig.dev](https://clig.dev)**: 默认仅安全预览 (显式传 `--yes` 才清理)、非 TTY 无配置直接拒行并指引、`stdout`/`stderr` 分流与清晰错误修复提示。
- **POSIX & GNU 规范**: 标准 `-h` / `--help`、`-V` / `--version`、`kebab-case` 长选项 (`--exclude` / `--include` / `--config`, 规则保留天数通过配置 `rules[].olderThanDays` 设定) 与一致 `0` / `1` / `130` 退出码。
- **[`NO_COLOR`](https://no-color.org)**: 尊重非空 `NO_COLOR`、`TERM=dumb` 与非 TTY 纯文本降级, 关键状态不单靠颜色传递。
- **XDG Base Directory**: v2 配置默认存于 `$XDG_CONFIG_HOME/sweep/config.json` (`~/.config/sweep/config.json` / `%APPDATA%\sweep\config.json`), Linux 回收站走 `$XDG_DATA_HOME/Trash`, 独立运行时隔离于 `~/.local/share/clis/runtime`。
- **12-Factor CLI**: 基于 [`@iyowei/sweep`](https://github.com/iyowei/clis/blob/main/packages/sweep/README.zh-CN.md) API 主包构建薄壳 CLI, 默认输出克制, 优先级链清晰 (`--config` > `SWEEP_CONFIG` > XDG 默认路径)。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [CLI 包文档入口](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/docs/README.md) / [命令面与输出设计](https://github.com/iyowei/clis/blob/main/packages/sweep-cli/docs/designs/cli-surface.md)
- [API 主包 (`@iyowei/sweep`)](https://github.com/iyowei/clis/blob/main/packages/sweep/README.zh-CN.md) / [产品文档与包级 ADR](https://github.com/iyowei/clis/blob/main/packages/sweep/docs/README.md)
- [工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

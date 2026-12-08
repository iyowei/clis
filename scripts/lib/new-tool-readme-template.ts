/**
 * `scripts/new-tool.ts` 使用的中英双语 README 模板生成器:
 * - CLI 包默认生成参考 `fan-cli` / `codd-cli` 的完整双语 README (运行要求、5 渠道安装、用法与契约、
 *   命令与旗标速查表、退出码、环境变量、6 项 CLI 规范与文档导航);
 * - API 可编程包保持纯库精简定位, 不塞入 Homebrew 或一键 shell 安装脚本;
 * - 所有包根 README 严禁相对链接 (统一使用 GitHub 绝对 URL), 中文统一使用半角 `, : ; ( )`。
 */
import type { NewToolSpec } from './new-tool-templates.ts';

function tapOwner(repo: string): string {
  const slash = repo.indexOf('/');
  return slash > 0 ? repo.slice(0, slash) : repo;
}

function renderCliInstallEn(spec: NewToolSpec): string {
  const owner = tapOwner(spec.repo);
  const rawBase = `https://raw.githubusercontent.com/${spec.repo}/main`;
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const env = spec.envPrefix;
  const hbScope = spec.macosOnly
    ? 'macOS, recommended'
    : 'macOS / Linux, recommended';
  const scriptScope = spec.macosOnly
    ? 'macOS, no Node / Bun prerequisite'
    : 'no Node / Bun prerequisite';
  const winDir = spec.cliDir.replaceAll('/', '\\');

  const winScript = spec.macosOnly
    ? ''
    : `
**Windows (PowerShell)**:

\`\`\`powershell
# default
irm \`
  ${rawBase}/${spec.cliDir}/install.ps1 \`
  | iex

# with custom remote URLs
$env:${env}_INSTALLER_URL = "https://mirror.example.com/${rawBase}/install.ps1"
$env:${env}_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:${env}_REGISTRY = "https://registry.npmmirror.com"
irm \`
  https://mirror.example.com/${rawBase}/${spec.cliDir}/install.ps1 \`
  | iex
\`\`\`
`;

  const winSource = spec.macosOnly
    ? ''
    : `
**Windows** (PowerShell):

\`\`\`powershell
# Add ${winDir}\\bin to user PATH (after running \`bun install && bun run build\`)
$bin = "$env:USERPROFILE\\tools\\clis\\${winDir}\\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
\`\`\`
`;

  const shHeader = spec.macosOnly ? '' : '\n**macOS / Linux**:\n';
  const srcHeader = spec.macosOnly ? '' : '\n**macOS / Linux**:\n';

  return `## Installation

> **Release status**: Currently \`0.1.0\` (\`private: true\` in-repo workspace package, pending first public npm and Homebrew release). Channels 1-4 below work once published; use **5. From source** to run from a repository clone today.

### 1. Homebrew (${hbScope})

Installs from the official tap ([\`${owner}/homebrew-tap\`](https://github.com/${owner}/homebrew-tap)) using Homebrew's \`bun\` runtime with a Node-free wrapper:

\`\`\`shell
brew install ${owner}/tap/${spec.bin}
\`\`\`

### 2. One-click script (${scriptScope})

Detects existing \`bun\` or \`node >= 22.18.0\` automatically; falls back to an isolated private Bun runtime under \`~/.local/share/clis/runtime\` and creates a Node-free wrapper at \`~/.local/bin/${spec.bin}\`. The package stub [install.sh](${blobBase}/${spec.cliDir}/install.sh) delegates to the repository root installer (\`--installer-url\` overrides the root installer URL); supports \`--installer-url\`, \`--bun-url\`, \`--registry\`, \`--from-tarball\`, or \`${env}_*\` environment variables:
${shHeader}
\`\`\`shell
# with curl
curl \\
  -fsSL \\
  ${rawBase}/${spec.cliDir}/install.sh \\
  | sh

# with wget
wget \\
  -qO- \\
  ${rawBase}/${spec.cliDir}/install.sh \\
  | sh

# with custom remote URLs (mirror both entry stub and root installer)
curl \\
  -fsSL \\
  https://mirror.example.com/${rawBase}/${spec.cliDir}/install.sh \\
  | sh \\
    -s -- \\
    --installer-url \\
      https://mirror.example.com/${rawBase}/install.sh \\
    --bun-url \\
      https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download \\
    --registry \\
      https://registry.npmmirror.com
\`\`\`
${winScript}
### 3. Zero install (quick trial)

\`\`\`shell
# with bun (works on pure-Bun hosts without Node)
bunx ${spec.cliPackage}

# with node (requires node >= 22.18.0)
npx ${spec.cliPackage}
\`\`\`

### 4. Global install (npm / bun)

> **Note**: Package-manager global installs (\`npm\` / \`bun install -g\`) symlink \`bin/${spec.bin}.mjs\` (\`#!/usr/bin/env node\`), which requires \`node\` (\`>= 22.18.0\`) on \`PATH\` (use Homebrew or the one-click script above on pure-Bun hosts without Node).

\`\`\`shell
npm install -g ${spec.cliPackage}
bun install -g ${spec.cliPackage}
\`\`\`

### 5. From source (development or bun-only without node)
${srcHeader}
\`\`\`shell
cd "<your clone>/clis"
bun install && bun run build

chmod +x ${spec.cliDir}/bin/${spec.bin} ${spec.cliDir}/bin/${spec.bin}.mjs
ln -sf "$PWD/${spec.cliDir}/bin/${spec.bin}" ~/.local/bin/${spec.bin}
\`\`\`
${winSource}`;
}

function renderCliInstallZh(spec: NewToolSpec): string {
  const owner = tapOwner(spec.repo);
  const rawBase = `https://raw.githubusercontent.com/${spec.repo}/main`;
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const env = spec.envPrefix;
  const hbScope = spec.macosOnly ? 'macOS 推荐' : 'macOS / Linux 推荐';
  const scriptScope = spec.macosOnly
    ? 'macOS, 无需预装 Node / Bun'
    : '无需预装 Node / Bun';
  const winDir = spec.cliDir.replaceAll('/', '\\');

  const winScript = spec.macosOnly
    ? ''
    : `
**Windows (PowerShell)**:

\`\`\`powershell
# 默认安装
irm \`
  ${rawBase}/${spec.cliDir}/install.ps1 \`
  | iex

# 自定义远程下载地址
$env:${env}_INSTALLER_URL = "https://mirror.example.com/${rawBase}/install.ps1"
$env:${env}_BUN_URL = "https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download"
$env:${env}_REGISTRY = "https://registry.npmmirror.com"
irm \`
  https://mirror.example.com/${rawBase}/${spec.cliDir}/install.ps1 \`
  | iex
\`\`\`
`;

  const winSource = spec.macosOnly
    ? ''
    : `
**Windows** (PowerShell):

\`\`\`powershell
# 先执行 bun install && bun run build, 再将 ${winDir}\\bin 加入用户 PATH
$bin = "$env:USERPROFILE\\tools\\clis\\${winDir}\\bin"
[Environment]::SetEnvironmentVariable(
  'Path',
  [Environment]::GetEnvironmentVariable('Path', 'User') + ";$bin",
  'User'
)
\`\`\`
`;

  const shHeader = spec.macosOnly ? '' : '\n**macOS / Linux**:\n';
  const srcHeader = spec.macosOnly ? '' : '\n**macOS / Linux**:\n';

  return `## 安装

> **发布状态**: 当前 \`0.1.0\` (\`private: true\` 仓内开发态, 尚未发布至公开 npm 与 Homebrew Tap)。以下渠道 1-4 在正式首发后即可直接使用; 首发前请通过 **5. 本地源码运行**。

### 1. Homebrew (${hbScope})

通过官方 Tap ([\`${owner}/homebrew-tap\`](https://github.com/${owner}/homebrew-tap)) 安装, 自动关联 Homebrew \`bun\` 运行时并生成免 Node 启动入口:

\`\`\`shell
brew install ${owner}/tap/${spec.bin}
\`\`\`

### 2. 一键脚本安装 (${scriptScope})

自动探测本机 \`bun\` 或 \`node >= 22.18.0\`; 若均未安装, 默认下载校验后装入 \`~/.local/share/clis/runtime\` 隔离私有 Bun (不污染全局环境) 并生成无需 Node 的 \`~/.local/bin/${spec.bin}\` 启动入口。外网脚本通过仓内 [install.sh](${blobBase}/${spec.cliDir}/install.sh) 转发至仓根主安装器 (\`--installer-url\` 指定主安装器镜像); 无法直连海外网络时可显式传 \`--installer-url\`、\`--bun-url\`、\`--registry\`、\`--from-tarball\`, 或设环境变量 \`${env}_INSTALLER_URL\` / \`${env}_BUN_URL\` / \`${env}_REGISTRY\`:
${shHeader}
\`\`\`shell
# 使用 curl
curl \\
  -fsSL \\
  ${rawBase}/${spec.cliDir}/install.sh \\
  | sh

# 使用 wget
wget \\
  -qO- \\
  ${rawBase}/${spec.cliDir}/install.sh \\
  | sh

# 自定义远程下载地址 (将入口包装脚本、仓根主安装器、Bun 与 npm 源均切换至镜像)
curl \\
  -fsSL \\
  https://mirror.example.com/${rawBase}/${spec.cliDir}/install.sh \\
  | sh \\
    -s -- \\
    --installer-url \\
      https://mirror.example.com/${rawBase}/install.sh \\
    --bun-url \\
      https://mirror.example.com/https://github.com/oven-sh/bun/releases/latest/download \\
    --registry \\
      https://registry.npmmirror.com
\`\`\`
${winScript}
### 3. 免安装体验

\`\`\`shell
# 使用 bun (纯 Bun 无 Node 可直接运行)
bunx ${spec.cliPackage}

# 使用 node (需宿主具备 node >= 22.18.0)
npx ${spec.cliPackage}
\`\`\`

### 4. 全局安装 (npm / bun)

> **注意**: 通过 \`npm install -g\` 或 \`bun install -g\` 全局装包生成的软链指向 \`bin/${spec.bin}.mjs\` (\`#!/usr/bin/env node\`), 需宿主 \`PATH\` 中有 \`node\` (\`>= 22.18.0\`); 纯 Bun 无 Node 的主机请使用上方 Homebrew 或一键脚本安装。

\`\`\`shell
npm install -g ${spec.cliPackage}
bun install -g ${spec.cliPackage}
\`\`\`

### 5. 本地源码运行 (开发或纯 Bun 无 Node 环境)
${srcHeader}
\`\`\`shell
cd "<克隆位置>/clis"
bun install && bun run build

chmod +x ${spec.cliDir}/bin/${spec.bin} ${spec.cliDir}/bin/${spec.bin}.mjs
ln -sf "$PWD/${spec.cliDir}/bin/${spec.bin}" ~/.local/bin/${spec.bin}
\`\`\`
${winSource}`;
}

/** 生成 CLI 包英文 README.md (含完整 5 渠道安装、命令契约、退出码、环境变量与 6 项标准) */
export function renderCliReadmeEn(spec: NewToolSpec): string {
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const treeBase = `https://github.com/${spec.repo}/tree/main`;
  const env = spec.envPrefix;
  const apiNote =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? `\nThis CLI is a thin parsing and rendering shell over [\`${spec.apiPackage}\`](${treeBase}/${spec.apiDir}#readme). For programmatic use in scripts or pipelines, import \`${spec.apiPackage}\` directly.\n`
      : '';
  const apiDocItem =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? `\n- [Core API package (\`${spec.apiPackage}\`)](${blobBase}/${spec.apiDir}/README.md)`
      : '';
  const platformReq = spec.macosOnly
    ? '- **Host platform**: macOS only (`package.json` declares `"os": ["darwin"]`; Linux/Windows package managers reject with `EBADPLATFORM`, and `install.ps1` rejects zero-network).'
    : '- **Host platform**: macOS, Linux, and Windows (standalone launchers with cwd-hijack protection and artifact SHA-256 self-verification).';
  const langPath = spec.macosOnly
    ? `\`~/.config/${spec.bin}/lang.json\``
    : `\`~/.config/${spec.bin}/lang.json\` / \`%APPDATA%\\${spec.bin}\\lang.json\``;

  return `# ${spec.cliPackage}

[![CI & Release](https://github.com/${spec.repo}/actions/workflows/release.yml/badge.svg)](https://github.com/${spec.repo}/actions/workflows/release.yml)

**English** | [中文](${blobBase}/${spec.cliDir}/README.zh-CN.md)

${spec.descEn}.
${apiNote}
## Requirements

- **Runtime & install paths**: Homebrew, \`install.sh\`, the repository POSIX wrapper \`bin/${spec.bin}\`, and \`bunx ${spec.cliPackage}\` work with Bun alone or Node.js (\`>= 22.18.0\`). By contrast, \`npx\` and global installs (\`npm install -g\` / \`bun install -g\`) symlink \`bin/${spec.bin}.mjs\` (\`#!/usr/bin/env node\`), requiring \`node\` (\`>= 22.18.0\`) on \`PATH\` to bootstrap before switching to Bun.
${platformReq}
- **Zero third-party runtime dependencies**.

${renderCliInstallEn(spec)}
## Usage

\`\`\`shell
# Run the default command or emit machine-readable JSON
${spec.bin}
${spec.bin} --json

# Switch display language (defaults to system, following OS UI language)
${spec.bin} lang
${spec.bin} lang en
${spec.bin} --lang en

# Print version / help, self-update, or uninstall cleanly
${spec.bin} --version
${spec.bin} --help
${spec.bin} update --check
${spec.bin} uninstall --dry-run
\`\`\`

> **\`--json\` envelope**: Success payloads are written to \`stdout\` (\`{ ok: true, ... }\`, exit \`0\`); failures are written to \`stderr\` (\`{ ok: false, error: { code, message } }\`, exit \`1\`).

## Commands and flags

| Command / Flag | Description |
| --- | --- |
| \`${spec.bin} lang [system\\|en\\|zh]\` | Show or save display language preference (${langPath}) |
| \`${spec.bin} update\` | Upgrade CLI via detected installer (\`--check\`, \`--pm\`, \`--registry\`, \`--force\`, \`--verbose\`, \`--json\`) |
| \`${spec.bin} uninstall\` | Remove CLI and config (\`--dry-run\`, \`--keep-config\`, \`-y/--yes\`, \`--pm\`, \`--verbose\`, \`--json\`) |
| \`--json\` | Emit structured JSON to \`stdout\` and error payloads to \`stderr\` |
| \`--lang <system\\|en\\|zh>\` | Override display language for this invocation |
| \`--\` | Stop option parsing for subsequent tokens |
| \`-V, --version\` | Print CLI version |
| \`-h, --help\` | Show usage help |

## Exit codes

- \`0\`: Completed successfully (including \`--help\`, \`--version\`, \`lang\`, \`update\`, and \`uninstall\`).
- \`1\`: Invalid arguments or runtime error.

## Environment variables

- \`${env}_LANG\` / \`CLIS_LANG\`: Override display language (\`system\` / \`en\` / \`zh\`, lower precedence than \`--lang\`, higher than ${langPath}).
- \`NO_COLOR\` / \`TERM=dumb\`: Disable ANSI colors and fall back to plain text.
- \`${env}_REGISTRY\` / \`CLIS_REGISTRY\` / \`NPM_CONFIG_REGISTRY\`: Custom npm registry URL used by \`${spec.bin} update\`.
- \`${env}_INSTALLER_URL\` / \`${env}_BUN_URL\`: Custom mirror URLs for one-click install scripts.

## Standards & Best Practices

- **AI-Agent Friendly & Deterministic Execution**: structured \`--json\` output on \`stdout\` and uniform \`{ ok: false, error: { code, message } }\` errors on \`stderr\`.
- **[clig.dev](https://clig.dev)**: clean \`stdout\`/\`stderr\` separation, actionable errors, and \`-h\`/\`--help\` everywhere.
- **POSIX & GNU CLI conventions**: \`-h\`/\`--help\`, \`-V\`/\`--version\`, \`--\`, and predictable exit codes (\`0\` / \`1\`).
- **[\`NO_COLOR\`](https://no-color.org)**: honors non-empty \`NO_COLOR\`, \`TERM=dumb\`, and non-TTY stream checks.
- **XDG Base Directory**: stores language settings in \`$XDG_CONFIG_HOME/${spec.bin}/lang.json\` (${langPath}) and private runtime in \`~/.local/share/clis/runtime\`.
- **12-Factor CLI**: thin shell with explicit precedence (\`--lang\` > \`${env}_LANG\` > \`CLIS_LANG\` > \`lang.json\` > OS locale).

## Development & Documentation

- [Development guide](${blobBase}/docs/development.md)${apiDocItem}
- [Repository documentation index](${blobBase}/docs/README.md)

## License

MIT
`;
}

/** 生成 CLI 包中文 README.zh-CN.md (与英文 1:1 章节对称, 含完整 5 渠道安装说明) */
export function renderCliReadmeZh(spec: NewToolSpec): string {
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const treeBase = `https://github.com/${spec.repo}/tree/main`;
  const env = spec.envPrefix;
  const apiNote =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? `\n本 CLI 是套在可编程 API 主包 [\`${spec.apiPackage}\`](${treeBase}/${spec.apiDir}#readme) 外层的参数解析与终端渲染薄壳。若需在脚本或自动化中编程调用, 请直接使用 \`${spec.apiPackage}\`。\n`
      : '';
  const apiDocItem =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? `\n- [可编程 API 主包 (\`${spec.apiPackage}\`)](${blobBase}/${spec.apiDir}/README.zh-CN.md)`
      : '';
  const platformReq = spec.macosOnly
    ? '- **宿主机**: 仅限 macOS (`package.json` 声明 `"os": ["darwin"]`, Linux / Windows 包管理器以 `EBADPLATFORM` 拒装, `install.ps1` 零外网拒装)。'
    : '- **宿主机**: 支持 macOS、Linux 与 Windows (自带防 `cwd` 劫持启动器与产物 SHA-256 自证)。';
  const langPath = spec.macosOnly
    ? `\`~/.config/${spec.bin}/lang.json\``
    : `\`~/.config/${spec.bin}/lang.json\` / \`%APPDATA%\\${spec.bin}\\lang.json\``;

  return `# ${spec.cliPackage}

[![CI & Release](https://github.com/${spec.repo}/actions/workflows/release.yml/badge.svg)](https://github.com/${spec.repo}/actions/workflows/release.yml)

[English](${blobBase}/${spec.cliDir}/README.md) | **中文**

${spec.descZh}。
${apiNote}
## 运行要求

- **双运行时与装包差异**: Homebrew、\`install.sh\` 一键脚本、仓内 \`bin/${spec.bin}\` 启动器与 \`bunx ${spec.cliPackage}\` 均可在纯 Bun 或纯 Node.js (\`>= 22.18.0\`) 环境下直接运行; 而 \`npx\` 以及 \`npm install -g\` / \`bun install -g\` 全局装包生成的软链指向 \`bin/${spec.bin}.mjs\` (\`#!/usr/bin/env node\`), 需由 OS 先拉起宿主 \`node\` (\`>= 22.18.0\`; 进入后若存在 Bun 会自动切入 Bun), 纯 Bun 无 Node 的主机请用「1. Homebrew」、「2. 一键脚本安装」、「3. \`bunx\`」或「5. 本地源码运行」。
${platformReq}
- **零第三方运行时依赖**。

${renderCliInstallZh(spec)}
## 用法

\`\`\`shell
# 执行默认命令或输出结构化 JSON
${spec.bin}
${spec.bin} --json

# 查看或切换显示语言 (默认 system 自动跟随操作系统语言)
${spec.bin} lang
${spec.bin} lang zh
${spec.bin} --lang zh

# 查看版本 / 帮助、自更新检查或卸载预览
${spec.bin} --version
${spec.bin} --help
${spec.bin} update --check
${spec.bin} uninstall --dry-run
\`\`\`

> **\`--json\` 输出口径**: 成功载荷写向 \`stdout\` (\`{ ok: true, ... }\`, 退 \`0\`); 失败载荷写向 \`stderr\` (\`{ ok: false, error: { code, message } }\`, 退 \`1\`)。

## 命令与旗标

| 命令 / 旗标 | 说明 |
| --- | --- |
| \`${spec.bin} lang [system\\|en\\|zh]\` | 查看或持久化显示语言偏好 (${langPath}) |
| \`${spec.bin} update\` | 自动识别安装来源升级到最新版 (\`--check\`、\`--pm\`、\`--registry\`、\`--force\`、\`--verbose\`、\`--json\`) |
| \`${spec.bin} uninstall\` | 彻底卸载 CLI 与配置 (\`--dry-run\`、\`--keep-config\`、\`-y/--yes\`、\`--pm\`、\`--verbose\`、\`--json\`) |
| \`--json\` | 以结构化 JSON 输出至 \`stdout\`, 错误载荷输出至 \`stderr\` |
| \`--lang <system\\|en\\|zh>\` | 单次覆盖显示语言 |
| \`--\` | 终止选项解析, 其后参数按位置参数处理 |
| \`-V, --version\` | 输出当前版本号 |
| \`-h, --help\` | 显示帮助信息 |

## 退出码

- \`0\`: 执行成功 (含 \`--help\`、\`--version\`、\`lang\`、\`update\` 与 \`uninstall\`)。
- \`1\`: 参数错误或运行期错误。

## 环境变量

- \`${env}_LANG\` / \`CLIS_LANG\`: 覆盖显示语言 (\`system\` / \`en\` / \`zh\`, 优先级次于 \`--lang\`, 高于 ${langPath})。
- \`NO_COLOR\` / \`TERM=dumb\`: 禁用终端 ANSI 颜色并降级为纯文本。
- \`${env}_REGISTRY\` / \`CLIS_REGISTRY\` / \`NPM_CONFIG_REGISTRY\`: \`${spec.bin} update\` 使用的自定义 npm 注册表地址。
- \`${env}_INSTALLER_URL\` / \`${env}_BUN_URL\`: 一键安装脚本使用的自定义镜像地址。

## 遵循的标准与最佳实践

- **AI-Agent 友好与确定性执行**: \`stdout\` 输出结构化 \`--json\`, \`stderr\` 统一输出 \`{ ok: false, error: { code, message } }\` 报错载荷。
- **[clig.dev](https://clig.dev)**: \`stdout\` 与 \`stderr\` 严格分流、可操作报错提示、全命令支持 \`-h\`/\`--help\`。
- **POSIX 与 GNU 惯例**: \`-h\`/\`--help\`、\`-V\`/\`--version\`、\`--\` 选项终止符与确定性退出码 (\`0\` / \`1\`)。
- **[\`NO_COLOR\`](https://no-color.org)**: 遵守非空 \`NO_COLOR\`、\`TERM=dumb\` 与非 TTY 纯文本降级。
- **XDG 基础目录**: 语言偏好存放于 \`$XDG_CONFIG_HOME/${spec.bin}/lang.json\` (${langPath}), 私有运行时存放于 \`~/.local/share/clis/runtime\`。
- **12-Factor CLI**: 薄壳与核心逻辑解耦, 配置优先级固定为 \`--lang\` > \`${env}_LANG\` > \`CLIS_LANG\` > \`lang.json\` > 操作系统语言。

## 开发与文档

- [开发指南](${blobBase}/docs/development.md)${apiDocItem}
- [仓库级工程技术文档总索引](${blobBase}/docs/README.md)

## 许可协议

MIT
`;
}

/** 生成 API 可编程包英文 README.md (不含 Homebrew / 一键 shell 安装) */
export function renderApiReadmeEn(spec: NewToolSpec): string {
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const treeBase = `https://github.com/${spec.repo}/tree/main`;
  const apiDir = spec.apiDir ?? `packages/${spec.id}`;
  const apiPkg = spec.apiPackage ?? `${spec.scope}/${spec.id}`;
  return `# ${apiPkg}

[![CI & Release](https://github.com/${spec.repo}/actions/workflows/release.yml/badge.svg)](https://github.com/${spec.repo}/actions/workflows/release.yml)

**English** | [中文](${blobBase}/${apiDir}/README.zh-CN.md)

${spec.descEn}.

This package is a **pure programmable library** (no \`bin\` command). For the \`${spec.bin}\` CLI command, see [\`${spec.cliPackage}\`](${treeBase}/${spec.cliDir}#readme).

> **Release status**: Currently \`0.1.0\` (\`private: true\` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Requirements

- **Dual runtime**: Bun or Node.js (\`>= 22.18.0\`, matching \`engines.node\`).
- Zero third-party runtime dependencies with full TypeScript declarations.

## Usage

\`\`\`ts
import { run } from '${apiPkg}';

console.log(run({ locale: 'en' }));
\`\`\`

## Development & Documentation

- [Development guide](${blobBase}/docs/development.md)
- [Companion CLI (\`${spec.cliPackage}\`)](${blobBase}/${spec.cliDir}/README.md)
- [Repository documentation index](${blobBase}/docs/README.md)

## License

MIT
`;
}

/** 生成 API 可编程包中文 README.zh-CN.md (不含 Homebrew / 一键 shell 安装) */
export function renderApiReadmeZh(spec: NewToolSpec): string {
  const blobBase = `https://github.com/${spec.repo}/blob/main`;
  const treeBase = `https://github.com/${spec.repo}/tree/main`;
  const apiDir = spec.apiDir ?? `packages/${spec.id}`;
  const apiPkg = spec.apiPackage ?? `${spec.scope}/${spec.id}`;
  return `# ${apiPkg}

[![CI & Release](https://github.com/${spec.repo}/actions/workflows/release.yml/badge.svg)](https://github.com/${spec.repo}/actions/workflows/release.yml)

[English](${blobBase}/${apiDir}/README.md) | **中文**

${spec.descZh}。

本包是**纯可编程 API 库** (不含 \`bin\` 命令行入口)。如需 \`${spec.bin}\` 命令行工具, 请见 [\`${spec.cliPackage}\`](${treeBase}/${spec.cliDir}#readme)。

> **发布状态**: 当前 \`0.1.0\` (\`private: true\` 仓内开发态, 尚未发布至公开 npm)。请通过克隆仓库或工作区依赖使用。

## 运行要求

- **双运行时**: Bun 或 Node.js (\`>= 22.18.0\`, 与 \`engines.node\` 对齐)。
- 零第三方运行时依赖, 随包附带完整 TypeScript 类型声明。

## 用法

\`\`\`ts
import { run } from '${apiPkg}';

console.log(run({ locale: 'zh' }));
\`\`\`

## 开发与文档

- [开发指南](${blobBase}/docs/development.md)
- [伴生 CLI (\`${spec.cliPackage}\`)](${blobBase}/${spec.cliDir}/README.zh-CN.md)
- [仓库级工程技术文档总索引](${blobBase}/docs/README.md)

## 许可协议

MIT
`;
}

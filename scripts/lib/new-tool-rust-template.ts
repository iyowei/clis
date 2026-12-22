/**
 * `scripts/new-tool.ts` 的纯 Rust 原生 CLI 脚手架模板渲染器 (`--lang rust`)。
 * 从 `scripts/templates/rust-cli/*.tmpl` 读取实体 Rust / Shell 模板并按工具规格替换占位符,
 * 开箱内嵌 `m3f` 与 `fan-cli` 沉淀的全套工程标准:
 * - `#![forbid(unsafe_code)]` 纯原生单二进制 + Rayon `-j/--jobs` 确定性并发;
 * - `fan-cli` 级克制视觉体系 (胶囊顶栏、80 列东亚对齐、渐变进度条、控制序列消毒、拼写纠错);
 * - 人类可读 `doctor` 诊断文案 (零内部编译器属性或阶段黑话);
 * - 有界缓存 TTL 与空间上限治理 (`cache [status|ttl|max-size|clean]`);
 * - 跨 CLI 契约单测 (`tests/cli_contracts.rs`) 与原生发布门禁 (`scripts/verify-release.sh`)。
 */
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import type { NewToolSpec } from './new-tool-templates.ts';

const RUST_TEMPLATE_DIR = resolve(import.meta.dir, '../templates/rust-cli');

const RUST_TEMPLATE_FILES: readonly string[] = [
  'Cargo.toml',
  'src/lib.rs',
  'src/main.rs',
  'src/io_util.rs',
  'src/i18n.rs',
  'src/cache.rs',
  'src/cli/ui.rs',
  'src/cli/help.rs',
  'src/cli/mod.rs',
  'tests/cli_contracts.rs',
  'scripts/verify-release.sh',
];

function escapeRustStr(s: string): string {
  return s.replaceAll('\\', '\\\\').replaceAll('"', '\\"');
}

function renderTemplateFile(
  relPath: string,
  tokens: Readonly<Record<string, string>>,
): string {
  let text = readFileSync(join(RUST_TEMPLATE_DIR, `${relPath}.tmpl`), 'utf8');
  for (const [k, v] of Object.entries(tokens)) {
    text = text.replaceAll(`{{${k}}}`, v);
  }
  return text;
}

function renderRustReadmeEn(spec: NewToolSpec): string {
  const repoUrl = `https://github.com/${spec.repo}`;
  const rawBase = `https://raw.githubusercontent.com/${spec.repo}/main`;
  const winBlock = spec.macosOnly
    ? ''
    : `
\`\`\`powershell
# Windows (PowerShell)
irm ${rawBase}/${spec.cliDir}/install.ps1 | iex
\`\`\`
`;
  return `# ${spec.id}

[![CI & Release](${repoUrl}/actions/workflows/release.yml/badge.svg)](${repoUrl}/actions/workflows/release.yml)

**English** | [中文](${repoUrl}/blob/main/${spec.cliDir}/README.zh-CN.md)

${spec.descEn} (100% pure Rust native binary, zero external runtime dependencies).

## Installation

### 1. Homebrew

\`\`\`shell
brew install iyowei/tap/${spec.id}
\`\`\`

### 2. One-Click Native Binary Installer

\`\`\`shell
# macOS / Linux
curl -fsSL ${rawBase}/${spec.cliDir}/install.sh | sh
\`\`\`
${winBlock}
### 3. From Source

Requires Rust 1.85+:

\`\`\`shell
cargo build --release -p ${spec.id}
\`\`\`

## Quick Start

\`\`\`shell
# Inspect runtime health, CPU cores, and bounded cache state
${spec.bin} doctor
${spec.bin} doctor --json

# Tune cache expiration (default: 7d TTL, 256 MB cap)
${spec.bin} cache
${spec.bin} cache ttl 14d
${spec.bin} cache clean
\`\`\`

## Environment Variables

| Variable | Effect |
| --- | --- |
| \`${spec.envPrefix}_LANG\` | Language override (\`zh\`, \`en\`, \`system\`) |
| \`${spec.envPrefix}_CACHE_DIR\` | Override local cache directory |
| \`${spec.envPrefix}_CACHE_TTL\` | Override cache expiration (e.g. \`12h\`, \`7d\`, \`never\`) |
| \`${spec.envPrefix}_CACHE_MAX_MB\` | Override cache max size in MB |
| \`NO_COLOR\` | Disable ANSI terminal colors |

## Exit Codes

| Code | Meaning |
| --- | --- |
| \`0\` | Command succeeded |
| \`1\` | Execution error or invalid arguments |
| \`130\` | Interrupted by \`SIGINT\` |
`;
}

function renderRustReadmeZh(spec: NewToolSpec): string {
  const repoUrl = `https://github.com/${spec.repo}`;
  const rawBase = `https://raw.githubusercontent.com/${spec.repo}/main`;
  const winBlock = spec.macosOnly
    ? ''
    : `
\`\`\`powershell
# Windows (PowerShell)
irm ${rawBase}/${spec.cliDir}/install.ps1 | iex
\`\`\`
`;
  return `# ${spec.id}

[![CI & Release](${repoUrl}/actions/workflows/release.yml/badge.svg)](${repoUrl}/actions/workflows/release.yml)

[English](${repoUrl}/blob/main/${spec.cliDir}/README.md) | **中文**

${spec.descZh} (100% 纯 Rust 原生单二进制, 零外部运行时依赖)。

## 安装

### 1. Homebrew

\`\`\`shell
brew install iyowei/tap/${spec.id}
\`\`\`

### 2. 一键原生二进制安装脚本

\`\`\`shell
# macOS / Linux
curl -fsSL ${rawBase}/${spec.cliDir}/install.sh | sh
\`\`\`
${winBlock}
### 3. 从源码构建

需要 Rust 1.85+:

\`\`\`shell
cargo build --release -p ${spec.id}
\`\`\`

## 快速上手

\`\`\`shell
# 诊断运行环境、多核能力与缓存状态
${spec.bin} doctor
${spec.bin} doctor --json

# 管理有界缓存有效期 (默认 7 天过期 + 256 MB 上限)
${spec.bin} cache
${spec.bin} cache ttl 14d
${spec.bin} cache clean
\`\`\`

## 环境变量

| 环境变量 | 作用 |
| --- | --- |
| \`${spec.envPrefix}_LANG\` | 语言覆盖 (\`zh\`、\`en\`、\`system\`) |
| \`${spec.envPrefix}_CACHE_DIR\` | 覆盖本地缓存目录 |
| \`${spec.envPrefix}_CACHE_TTL\` | 覆盖缓存有效期 (如 \`12h\`、\`7d\`、\`never\`) |
| \`${spec.envPrefix}_CACHE_MAX_MB\` | 覆盖缓存空间上限 (MB) |
| \`NO_COLOR\` | 禁用终端 ANSI 颜色 |

## 退出码

| 退出码 | 含义 |
| --- | --- |
| \`0\` | 命令执行成功 |
| \`1\` | 运行错误或参数无效 |
| \`130\` | 收到 \`SIGINT\` 中断信号 |
`;
}

export function buildRustCliFiles(
  spec: NewToolSpec,
  licenseText: string,
): Array<readonly [string, string]> {
  const tokens: Record<string, string> = {
    ID: spec.id,
    BIN: spec.bin,
    BIN_UPPER: spec.bin.toUpperCase(),
    LIB_NAME: spec.id.replaceAll('-', '_'),
    ENV_PREFIX: spec.envPrefix,
    DESC_ZH: escapeRustStr(spec.descZh),
    DESC_EN: escapeRustStr(spec.descEn),
    REPO: spec.repo,
    CLI_DIR: spec.cliDir,
  };
  const d = spec.cliDir;
  const rendered: Array<readonly [string, string]> = RUST_TEMPLATE_FILES.map(
    (rel) => [`${d}/${rel}`, renderTemplateFile(rel, tokens)],
  );
  rendered.push(
    [`${d}/README.md`, renderRustReadmeEn(spec)],
    [`${d}/README.zh-CN.md`, renderRustReadmeZh(spec)],
    [`${d}/CHANGELOG.md`, '# Changelog\n'],
    [`${d}/LICENSE`, licenseText],
  );
  return rendered;
}

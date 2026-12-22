/**
 * `scripts/new-tool.ts` 的仓根索引文档同步助手:
 * 负责将新增工具自动登记到根 `README.md`、`README.zh-CN.md`、`CONTRIBUTING.md`、
 * `CONTRIBUTING.zh-CN.md` 与 `docs/README.md` (遵循 ADR 0019 不建空 `docs/`, 无独立文档时直链包根 README)。
 * 所有同步均幂等且仅在目标文件存在时触发, 兼容隔离模拟仓测试。
 */
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import type { NewToolSpec } from './new-tool-templates.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  type ToolManifestEntry,
  type ToolsManifest,
} from './tools-manifest.ts';

/** 向根 tsconfig.json 的 compilerOptions.paths 插入新包源码路径映射 */
export function insertTsconfigPath(
  tsconfigText: string,
  pkgName: string,
  targetPath: string,
): string {
  if (tsconfigText.includes(`"${pkgName}"`)) return tsconfigText;
  const match = /("paths"\s*:\s*\{[\s\S]*?)(\n\s*\})/.exec(tsconfigText);
  if (match === null) {
    throw new Error('根 tsconfig.json 找不到 compilerOptions.paths 块');
  }
  const block = match[1]!;
  const trimmed = block.trimEnd();
  const needsComma = !trimmed.endsWith(',') && !trimmed.endsWith('{');
  const insertion = `${needsComma ? ',' : ''}\n      "${pkgName}": ["${targetPath}"]`;
  return (
    tsconfigText.slice(0, match.index + trimmed.length) +
    insertion +
    tsconfigText.slice(match.index + trimmed.length)
  );
}

/** 校验新增工具与 tools.manifest.json 不存在 id / bin / envPrefix / 包名碰撞 */
export function assertNoManifestCollisions(
  tools: readonly ToolManifestEntry[],
  spec: NewToolSpec,
): void {
  if (tools.some((t) => t.id === spec.id || t.bin === spec.bin)) {
    throw new Error(`工具 "${spec.id}" 已登记在 ${TOOLS_MANIFEST_FILENAME} 中`);
  }
  if (tools.some((t) => t.envPrefix === spec.envPrefix)) {
    throw new Error(
      `环境变量前缀 "${spec.envPrefix}" 与 ${TOOLS_MANIFEST_FILENAME} 中已有工具冲突`,
    );
  }
  if (
    tools.some(
      (t) =>
        t.package === spec.cliPackage ||
        (spec.apiPackage !== undefined && t.apiPackage === spec.apiPackage),
    )
  ) {
    throw new Error(
      `包名 "${spec.cliPackage}" 或 "${spec.apiPackage ?? ''}" 与已有工具冲突`,
    );
  }
}

/** 向根 Cargo.toml 的 [workspace] members 显式列表插入新 Rust 包路径 */
export function insertCargoWorkspaceMember(
  cargoTomlText: string,
  memberPath: string,
): string {
  if (cargoTomlText.includes(`"${memberPath}"`)) return cargoTomlText;
  const match = /(members\s*=\s*\[)([\s\S]*?)(\])/.exec(cargoTomlText);
  if (match === null) {
    throw new Error('根 Cargo.toml 找不到 [workspace] members 列表');
  }
  const inner = match[2]!;
  const isMultiline = inner.includes('\n');
  let nextInner: string;
  if (isMultiline) {
    const trimmed = inner.trimEnd();
    const needsComma = trimmed.length > 0 && !trimmed.endsWith(',');
    nextInner = `${trimmed}${needsComma ? ',' : ''}\n  "${memberPath}",\n`;
  } else {
    const trimmed = inner.trim();
    nextInner =
      trimmed.length === 0
        ? `"${memberPath}"`
        : `${trimmed.replace(/,\s*$/, '')}, "${memberPath}"`;
  }
  return (
    cargoTomlText.slice(0, match.index + match[1]!.length) +
    nextInner +
    cargoTomlText.slice(match.index + match[1]!.length + inner.length)
  );
}

/** 构造 tools.manifest.json 新条目 (自动填充 Homebrew 与 macOS-only 拒装理由) */
export function buildToolManifestEntry(spec: NewToolSpec): ToolManifestEntry {
  const isRust = spec.lang === 'rust';
  return {
    id: spec.id,
    bin: spec.bin,
    ...(isRust ? { runtime: 'native-binary' as const } : {}),
    package: spec.cliPackage,
    ...(spec.apiPackage !== undefined ? { apiPackage: spec.apiPackage } : {}),
    cliDir: spec.cliDir,
    ...(spec.apiDir !== undefined ? { apiDir: spec.apiDir } : {}),
    envPrefix: spec.envPrefix,
    aliases:
      isRust || spec.single
        ? [spec.id]
        : [spec.id, `${spec.id}-cli`, spec.cliPackage],
    platforms: spec.macosOnly ? ['darwin'] : ['darwin', 'linux', 'win32'],
    entryFile: isRust ? spec.bin : `${spec.bin}.mjs`,
    distFile: isRust ? spec.bin : 'cli.js',
    descZh: spec.descZh,
    descEn: spec.descEn,
    ...(spec.menuDescZh !== undefined ? { menuDescZh: spec.menuDescZh } : {}),
    ...(spec.menuDescEn !== undefined ? { menuDescEn: spec.menuDescEn } : {}),
    ...(spec.macosOnly
      ? {
          unsupportedOsReasonZh: '依赖 macOS 专属系统能力',
          unsupportedOsReasonEn: 'requires macOS-only system capabilities',
        }
      : {}),
    homebrew: {
      desc:
        spec.homebrewDesc ??
        (spec.descEn.slice(0, 80).replace(/\.+$/, '').trim() ||
          `${spec.id} command-line tool`),
      macosOnly: spec.macosOnly,
    },
  };
}

/** 以与 Prettier 一致的紧凑短数组格式序列化 tools.manifest.json */
export function formatCompactToolsManifest(manifest: ToolsManifest): string {
  const normalized = {
    ...manifest,
    tools: manifest.tools.map((tool) => {
      if (tool.runtime !== 'native-binary') return tool;
      const { entryFile: _e, distFile: _d, ...rest } = tool;
      return rest;
    }),
  };
  return `${JSON.stringify(normalized, null, 2).replace(
    /\[\n(\s+)"([^"]+)"(?:,\n\s+"([^"]+)")*\n\s+\]/g,
    (block) => {
      const items = [...block.matchAll(/"([^"]+)"/g)].map((m) => `"${m[1]}"`);
      const inline = `[${items.join(', ')}]`;
      return inline.length <= 58 ? inline : block;
    },
  )}\n`;
}

function insertAtSectionEnd(
  root: string,
  relFile: string,
  heading: string,
  lines: readonly string[],
  marker: string,
  dryRun: boolean,
): boolean {
  const abs = join(root, relFile);
  if (!existsSync(abs)) return false;
  const before = readFileSync(abs, 'utf8');
  if (before.includes(marker)) return false;
  const headingIdx = before.indexOf(heading);
  if (headingIdx === -1) return false;
  const nextSectionIdx = before.indexOf('\n## ', headingIdx + heading.length);
  const insertAt = nextSectionIdx === -1 ? before.length : nextSectionIdx;
  const prefix = before.slice(0, insertAt).trimEnd();
  const suffix = before.slice(insertAt);
  const block = lines.join('\n');
  const after = `${prefix}\n${block}\n${suffix.startsWith('\n') ? suffix : `\n${suffix}`}`;
  if (!dryRun) writeFileSync(abs, after, 'utf8');
  return true;
}

function insertBeforeMarkerLine(
  root: string,
  relFile: string,
  anchor: string,
  lines: readonly string[],
  marker: string,
  dryRun: boolean,
): boolean {
  const abs = join(root, relFile);
  if (!existsSync(abs)) return false;
  const before = readFileSync(abs, 'utf8');
  if (before.includes(marker)) return false;
  const anchorIdx = before.indexOf(anchor);
  if (anchorIdx === -1) return false;
  const lineStart = before.lastIndexOf('\n', anchorIdx);
  const insertAt = lineStart === -1 ? 0 : lineStart + 1;
  const after = `${before.slice(0, insertAt)}${lines.join('\n')}\n${before.slice(insertAt)}`;
  if (!dryRun) writeFileSync(abs, after, 'utf8');
  return true;
}

function buildDocsIndexLines(spec: NewToolSpec): string[] {
  if (spec.lang === 'rust') {
    return [
      `- **\`${spec.id}\` (${spec.descZh}, 纯 Rust 原生单二进制, 待首发 \`publish = false\`)**: 用户向用法见 [README](../${spec.cliDir}/README.zh-CN.md)。`,
    ];
  }
  if (spec.apiPackage !== undefined && spec.apiDir !== undefined) {
    return [
      `- **\`${spec.id}\` (${spec.descZh}, 双包, 待首发 \`private: true\`)**:`,
      `  - 主包 / API 包 (\`${spec.apiPackage}\`, \`${spec.apiDir}\`): [包 README](../${spec.apiDir}/README.zh-CN.md);`,
      `  - CLI 薄壳包 (\`${spec.cliPackage}\`, \`${spec.cliDir}\`, 命令 \`${spec.bin}\`): [CLI README](../${spec.cliDir}/README.zh-CN.md)。`,
    ];
  }
  return [
    `- **\`${spec.id}\` (${spec.descZh}, 单包, 待首发 \`private: true\`)**: 用户向用法见 [README](../${spec.cliDir}/README.zh-CN.md)。`,
  ];
}

function buildContributingEnLines(spec: NewToolSpec): string[] {
  if (spec.lang === 'rust') {
    return [
      `- \`${spec.cliDir}\`: the \`${spec.bin}\` pure-Rust native CLI, ${spec.descEn} (pending first release, \`publish = false\`).`,
    ];
  }
  const lines = [
    `- \`${spec.cliDir}\`: the \`${spec.bin}\` CLI, ${spec.descEn}, \`${spec.cliPackage}\` (pending first npm release, \`private: true\`).`,
  ];
  if (spec.apiPackage !== undefined && spec.apiDir !== undefined) {
    lines.push(
      `- \`${spec.apiDir}\`: the programmable API behind \`${spec.bin}\`, \`${spec.apiPackage}\` (pending first npm release, \`private: true\`).`,
    );
  }
  return lines;
}

function buildContributingZhLines(spec: NewToolSpec): string[] {
  if (spec.lang === 'rust') {
    return [
      `- \`${spec.cliDir}\`: \`${spec.bin}\` 纯 Rust 原生命令行工具, ${spec.descZh} (待首发, \`publish = false\`)。`,
    ];
  }
  const lines = [
    `- \`${spec.cliDir}\`: \`${spec.bin}\` 命令行工具, ${spec.descZh}, \`${spec.cliPackage}\` (待首发, \`private: true\`)。`,
  ];
  if (spec.apiPackage !== undefined && spec.apiDir !== undefined) {
    lines.push(
      `- \`${spec.apiDir}\`: \`${spec.bin}\` 的可编程 API 包, \`${spec.apiPackage}\` (待首发, \`private: true\`)。`,
    );
  }
  return lines;
}

/** 同步根 README、CONTRIBUTING 与 docs/README.md (dryRun 仅返回将被更新的相对路径) */
export function syncRootDocIndexes(
  root: string,
  spec: NewToolSpec,
  dryRun: boolean,
): string[] {
  const updated: string[] = [];
  const apiEnRef =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? ` (API: [\`${spec.apiPackage}\`](${spec.apiDir}/README.md))`
      : '';
  const apiZhRef =
    spec.apiPackage !== undefined && spec.apiDir !== undefined
      ? ` (可编程 API 见 [\`${spec.apiPackage}\`](${spec.apiDir}/README.zh-CN.md))`
      : '';
  const readmeEnLine =
    spec.lang === 'rust'
      ? `- **\`${spec.cliPackage}\`**: the \`${spec.bin}\` pure-Rust native CLI, ${spec.descEn} (currently \`0.1.0\`, \`publish = false\` pending first release); setup and usage live in its [README](${spec.cliDir}/README.md).`
      : `- **\`${spec.cliPackage}\`**: the \`${spec.bin}\` CLI, ${spec.descEn} (currently \`0.1.0\`, \`private: true\` pending first npm release); setup and usage live in its [README](${spec.cliDir}/README.md)${apiEnRef}.`;
  const readmeZhLine =
    spec.lang === 'rust'
      ? `- **\`${spec.cliPackage}\`**: \`${spec.bin}\` 纯 Rust 原生命令行工具, ${spec.descZh} (当前 \`0.1.0\`, \`publish = false\` 待首发), 安装与用法见 [README](${spec.cliDir}/README.zh-CN.md)。`
      : `- **\`${spec.cliPackage}\`**: \`${spec.bin}\` 命令行工具, ${spec.descZh} (当前 \`0.1.0\`, \`private: true\` 待首发), 安装与用法见 [README](${spec.cliDir}/README.zh-CN.md)${apiZhRef}。`;

  if (
    insertAtSectionEnd(
      root,
      'README.md',
      '## Packages',
      [readmeEnLine],
      `${spec.cliDir}/README.md`,
      dryRun,
    )
  ) {
    updated.push('README.md');
  }

  if (
    insertAtSectionEnd(
      root,
      'README.zh-CN.md',
      '## 包',
      [readmeZhLine],
      `${spec.cliDir}/README.zh-CN.md`,
      dryRun,
    )
  ) {
    updated.push('README.zh-CN.md');
  }

  if (
    insertBeforeMarkerLine(
      root,
      'CONTRIBUTING.md',
      '- `packages/cli-updater`:',
      buildContributingEnLines(spec),
      `\`${spec.cliDir}\``,
      dryRun,
    )
  ) {
    updated.push('CONTRIBUTING.md');
  }

  if (
    insertBeforeMarkerLine(
      root,
      'CONTRIBUTING.zh-CN.md',
      '- `packages/cli-updater`:',
      buildContributingZhLines(spec),
      `\`${spec.cliDir}\``,
      dryRun,
    )
  ) {
    updated.push('CONTRIBUTING.zh-CN.md');
  }

  if (
    insertBeforeMarkerLine(
      root,
      'docs/README.md',
      '- **`@iyowei/cli-updater`',
      buildDocsIndexLines(spec),
      `\`${spec.cliDir}\``,
      dryRun,
    )
  ) {
    updated.push('docs/README.md');
  }

  return updated;
}

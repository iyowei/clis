/**
 * Homebrew Formula 确定性生成与 Tap 清单核心 (纯函数, 零网络)。
 *
 * 发现口径:
 * - 通过 `listWorkspacePackages` 自动扫描仓内全部带 `bin` 的 CLI 包;
 * - 仅纳入「已公开发布 (`private !== true`) 且运行期零第三方依赖 (`listRuntimeDeps === []`)」的 CLI 包:
 *   Homebrew macOS 沙箱在 `def install` 阶段禁止联网拉依赖, 零依赖自包含产物可直接离线安装;
 * - 未首发包 (`private: true`) 与带运行期外部依赖的脚手架 (`create-clis`) 自动跳过并报告原因,
 *   待包移除 `"private": true` 首发后自动纳管, 零硬编码版本号漂移。
 */
import { createHash, timingSafeEqual } from 'node:crypto';

import {
  type ToolsManifest,
  isMacOsOnlyTool,
  tryLoadToolsManifest,
} from './tools-manifest.ts';
import {
  type WorkspacePackage,
  listRuntimeDeps,
  listWorkspacePackages,
} from './workspace.ts';

/** 默认官方 npm registry */
export const DEFAULT_NPM_REGISTRY = 'https://registry.npmjs.org';

/** 默认 Homebrew Tap 仓库 */
export const DEFAULT_TAP_REPO = 'iyowei/homebrew-tap';

/** 本仓 GitHub 主页前缀 */
export const REPO_GITHUB_BASE = 'https://github.com/iyowei/clis';

/** 面向 Homebrew 审核规范 (desc <= 80 ASCII 字符、无首冠词与句末句点) 的产品补充目录 */
export interface HomebrewToolProfile {
  /** 符合 `brew audit --strict` 的英文简介 (<= 80 字符, 无句末句点) */
  desc: string;
  /** 是否仅限 macOS (`depends_on :macos`) */
  macosOnly?: boolean;
  /** 安装后额外提示 (`def caveats`) */
  caveats?: string;
  /** `test do` 核验 `--help --lang en` 时匹配的期望子串 (默认 `Usage`) */
  testHelpMatch?: string;
}

/** 从 tools.manifest.json 派生 Homebrew 产品补充目录 (单一事实源, 零手工复制) */
export function buildHomebrewCatalog(
  manifest: ToolsManifest | null,
): Readonly<Record<string, HomebrewToolProfile>> {
  if (manifest === null) return {};
  const catalog: Record<string, HomebrewToolProfile> = {};
  for (const tool of manifest.tools) {
    if (tool.homebrew === undefined) continue;
    catalog[tool.bin] = {
      desc: tool.homebrew.desc,
      macosOnly: tool.homebrew.macosOnly ?? isMacOsOnlyTool(tool),
      ...(tool.homebrew.caveats !== undefined
        ? { caveats: tool.homebrew.caveats }
        : {}),
      ...(tool.homebrew.testHelpMatch !== undefined
        ? { testHelpMatch: tool.homebrew.testHelpMatch }
        : {}),
    };
  }
  return catalog;
}

export const HOMEBREW_TOOL_CATALOG: Readonly<
  Record<string, HomebrewToolProfile>
> = buildHomebrewCatalog(tryLoadToolsManifest());

/** 单个工作区 CLI 包的 Homebrew 资格盘点项 */
export interface DiscoveredHomebrewCli {
  /** Formula / 命令名 (如 fan / sweep / codd) */
  formula: string;
  /** npm 包名 (如 @iyowei/fan-cli) */
  packageName: string;
  /** 相对仓库根路径 (如 packages/fan-cli) */
  dir: string;
  /** 工作区 package.json 声明版本 */
  workspaceVersion: string;
  /** 入口 bin 相对包根路径 (如 bin/fan.mjs) */
  binRel: string;
  /** 许可证标识 */
  license: string;
  /** 符合 Homebrew 规范的简介 */
  desc: string;
  /** 项目子包主页 URL */
  homepage: string;
  /** 是否仅限 macOS */
  macosOnly: boolean;
  /** 可选 caveats 说明 */
  caveats?: string;
  /** `test do` 期望帮助输出子串 */
  testHelpMatch: string;
  /** 是否满足零依赖离线 Homebrew 安装条件 */
  eligible: boolean;
  /** 若不满足资格, 给出确定性跳过原因 */
  skipReason?: string;
}

/** 渲染单个 Ruby Formula 所需的完整不可变规格 */
export interface HomebrewFormulaSpec {
  formula: string;
  packageName: string;
  version: string;
  desc: string;
  homepage: string;
  tarballUrl: string;
  sha256: string;
  license: string;
  binRel: string;
  macosOnly: boolean;
  caveats?: string;
  testHelpMatch?: string;
}

/** 计算二进制内容的 64 位小写 SHA-256 摘要 */
export function computeSha256Hex(bytes: Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex');
}

/** 校验下载的 npm tarball 是否匹配 registry 声明的 SRI (sha512/sha256 多摘要) 或 SHA-1 shasum */
export function verifyTarballIntegrityOrShasum(
  bytes: Uint8Array,
  integrity: string | undefined,
  shasum: string | undefined,
  label: string,
): void {
  if (typeof integrity === 'string' && integrity.trim() !== '') {
    const tokens = integrity.split(/\s+/).filter(Boolean);
    let supportedCount = 0;
    let lastAlgo = '';
    for (const token of tokens) {
      const dash = token.indexOf('-');
      if (dash <= 0) continue;
      const algo = token.slice(0, dash).toLowerCase();
      if (algo !== 'sha512' && algo !== 'sha256') continue;
      supportedCount += 1;
      lastAlgo = algo;
      const expected = Buffer.from(token.slice(dash + 1), 'base64');
      const actual = createHash(algo).update(bytes).digest();
      if (
        expected.length > 0 &&
        expected.length === actual.length &&
        timingSafeEqual(expected, actual)
      ) {
        return;
      }
    }
    if (supportedCount > 0) {
      throw new Error(`${label} tarball SRI (${lastAlgo}) 校验不匹配`);
    }
  }
  if (typeof shasum === 'string' && /^[a-f0-9]{40}$/i.test(shasum)) {
    const expected = Buffer.from(shasum, 'hex');
    const actual = createHash('sha1').update(bytes).digest();
    if (
      expected.length === actual.length &&
      timingSafeEqual(expected, actual)
    ) {
      return;
    }
    throw new Error(`${label} tarball SHA-1 校验不匹配`);
  }
  throw new Error(`${label} 缺少有效的 dist.integrity 或 dist.shasum 校验信息`);
}

/** 按 Homebrew 命名规范将 formula 短名转换为 Ruby 类名 (如 `my-cli` -> `MyCli`) */
export function toFormulaClassName(formulaName: string): string {
  const cleaned = formulaName.trim();
  if (!/^[a-z0-9][a-z0-9@._+-]*$/i.test(cleaned)) {
    throw new Error(`非法 Homebrew Formula 名称: "${formulaName}"`);
  }
  const normalized = cleaned.replace(/@/g, 'AT').replace(/\+/g, 'x');
  return normalized
    .split(/[-_.]+/)
    .filter((part) => part !== '')
    .map((part) => `${part[0]!.toUpperCase()}${part.slice(1)}`)
    .join('');
}

/** 将任意 package.json description 清洗为满足 Homebrew audit 口径的 ASCII 简介 (<= 80 字符) */
export function sanitizeFormulaDesc(raw: string, formulaName: string): string {
  // 剔除非 ASCII 后缀说明 (如包 description 末尾的中文补充句)
  let text = raw
    .replace(/[^\x20-\x7e]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  // 去掉末尾句点/标点
  text = text.replace(/[.!?。；;:]+$/g, '').trim();
  // 去掉开头冠词与与 formula 同名的前缀 (brew audit 禁令)
  text = text.replace(/^(?:a|an|the)\s+/i, '').trim();
  const namePrefixRe = new RegExp(
    `^${formulaName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\s*[:\\-–—]?\\s*`,
    'i',
  );
  if (namePrefixRe.test(text)) {
    const stripped = text.replace(namePrefixRe, '').trim();
    if (stripped.length >= 12) text = stripped;
  }
  if (text.length > 80) {
    text = text
      .slice(0, 77)
      .replace(/\s+\S*$/, '')
      .trim();
  }
  return text === '' ? `Command-line tool ${formulaName}` : text;
}

/** 构造 npm registry 标准 tarball 下载 URL (兼容 scoped 与 unscoped 包) */
export function buildNpmTarballUrl(
  packageName: string,
  version: string,
  registry: string = DEFAULT_NPM_REGISTRY,
): string {
  const base = registry.replace(/\/+$/, '');
  const unscoped = packageName.includes('/')
    ? packageName.split('/')[1]!
    : packageName;
  return `${base}/${packageName}/-/${unscoped}-${version}.tgz`;
}

function escapeRubyDoubleQuoted(value: string): string {
  return value
    .replaceAll('\\', '\\\\')
    .replaceAll('"', '\\"')
    .replace(/#(?=[@${])/g, '\\#')
    .replaceAll('\r', '')
    .replaceAll('\n', ' ');
}

function resolvePrimaryBin(
  pkg: WorkspacePackage,
): { binName: string; binRel: string } | null {
  const raw = pkg.manifest.bin;
  if (typeof raw === 'string' && raw.trim() !== '') {
    const fallbackName = pkg.name.includes('/')
      ? pkg.name.split('/')[1]!
      : pkg.name;
    return { binName: fallbackName, binRel: raw.replace(/^\.\//, '') };
  }
  if (raw !== null && typeof raw === 'object' && !Array.isArray(raw)) {
    const entries = Object.entries(raw as Record<string, unknown>)
      .filter((pair): pair is [string, string] => typeof pair[1] === 'string')
      .sort(([a], [b]) => a.localeCompare(b));
    if (entries.length > 0) {
      const [binName, binRel] = entries[0]!;
      return { binName, binRel: binRel.replace(/^\.\//, '') };
    }
  }
  return null;
}

/** 扫描工作区全部 CLI 包并判定 Homebrew Formula 生成资格 */
export function discoverHomebrewClis(
  repoRoot: string,
): DiscoveredHomebrewCli[] {
  const pkgs = listWorkspacePackages(repoRoot);
  const catalog = buildHomebrewCatalog(tryLoadToolsManifest(repoRoot));
  const out: DiscoveredHomebrewCli[] = [];

  for (const pkg of pkgs) {
    const bin = resolvePrimaryBin(pkg);
    if (bin === null) continue;

    const isPrivate = pkg.manifest.private === true;
    const runtimeDeps = listRuntimeDeps(pkg);
    const version =
      typeof pkg.manifest.version === 'string' ? pkg.manifest.version : '0.0.0';
    const license =
      typeof pkg.manifest.license === 'string' && pkg.manifest.license !== ''
        ? pkg.manifest.license
        : 'MIT';
    const rawDesc =
      typeof pkg.manifest.description === 'string'
        ? pkg.manifest.description
        : '';
    const profile = catalog[bin.binName];
    const desc = profile?.desc ?? sanitizeFormulaDesc(rawDesc, bin.binName);
    const homepage = `${REPO_GITHUB_BASE}/tree/main/${pkg.dir}`;

    let skipReason: string | undefined;
    if (isPrivate) {
      skipReason = '包标记为 private: true (尚未在 npm 公开发布)';
    } else if (runtimeDeps.length > 0) {
      skipReason = `声明了运行期外部依赖 (${runtimeDeps.join(', ')}), 不满足 Homebrew 沙箱零联网离线安装`;
    }

    out.push({
      formula: bin.binName,
      packageName: pkg.name,
      dir: pkg.dir,
      workspaceVersion: version,
      binRel: bin.binRel,
      license,
      desc,
      homepage,
      macosOnly: profile?.macosOnly === true,
      ...(profile?.caveats !== undefined ? { caveats: profile.caveats } : {}),
      testHelpMatch: profile?.testHelpMatch ?? 'Usage',
      eligible: skipReason === undefined,
      ...(skipReason !== undefined ? { skipReason } : {}),
    });
  }

  return out.sort((a, b) => a.formula.localeCompare(b.formula));
}

const SAFE_BIN_REL_RE = /^[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/;

function assertSafeBinRel(binRel: string, formula: string): string {
  const cleaned = binRel.replace(/^\.\//, '');
  if (!SAFE_BIN_REL_RE.test(cleaned) || cleaned.split('/').includes('..')) {
    throw new Error(
      `Formula ${formula} 的 binRel 必须为安全相对路径 (禁止 Shell 元字符与 ..): "${binRel}"`,
    );
  }
  return cleaned;
}

/** 将单个 Formula 规格渲染为确定性 Ruby Formula 源码 (`Formula/<name>.rb`) */
export function renderHomebrewFormula(spec: HomebrewFormulaSpec): string {
  if (!/^[a-f0-9]{64}$/i.test(spec.sha256)) {
    throw new Error(
      `Formula ${spec.formula} 的 sha256 必须为 64 位十六进制字符串, 实际为: "${spec.sha256}"`,
    );
  }
  if (!/^https?:\/\//i.test(spec.tarballUrl)) {
    throw new Error(
      `Formula ${spec.formula} 的 tarballUrl 必须为 http(s) URL, 实际为: "${spec.tarballUrl}"`,
    );
  }
  const className = toFormulaClassName(spec.formula);
  const desc = escapeRubyDoubleQuoted(spec.desc);
  const homepage = escapeRubyDoubleQuoted(spec.homepage);
  const tarballUrl = escapeRubyDoubleQuoted(spec.tarballUrl);
  const sha256 = spec.sha256.toLowerCase();
  const license = escapeRubyDoubleQuoted(spec.license);
  const binName = escapeRubyDoubleQuoted(spec.formula);
  const binRel = assertSafeBinRel(spec.binRel, spec.formula);
  const testMatch = escapeRubyDoubleQuoted(spec.testHelpMatch ?? 'Usage');

  const lines: string[] = [
    '# typed: false',
    '# frozen_string_literal: true',
    '',
    `class ${className} < Formula`,
    `  desc "${desc}"`,
    `  homepage "${homepage}"`,
    `  url "${tarballUrl}"`,
    `  sha256 "${sha256}"`,
    `  license "${license}"`,
    '',
    '  depends_on "bun"',
  ];

  if (spec.macosOnly) {
    lines.push('  depends_on :macos');
  }

  lines.push(
    '',
    '  def install',
    '    libexec.install Dir["*"]',
    `    (bin/"${binName}").write <<~SH`,
    '      #!/bin/sh',
    '      export CLIS_ENTRY_ARGV1="$0"',
    '      unset BUN_OPTIONS BUN_INSPECT_PRELOAD',
    '      export CLIS_BUN_ISOLATED=1',
    '      if [ "${1:-}" = "--" ]; then',
    '        set -- -- "$@"',
    '      fi',
    `      exec "#{Formula["bun"].opt_bin}/bun" --config="#{libexec}/bin/bunfig.toml" --no-env-file "#{libexec}/${binRel}" "$@"`,
    '    SH',
    `    chmod 0755, bin/"${binName}"`,
    '  end',
  );

  if (spec.caveats !== undefined && spec.caveats.trim() !== '') {
    if (
      /[\0\r]/.test(spec.caveats) ||
      spec.caveats.split('\n').some((line) => line.trim() === 'EOS')
    ) {
      throw new Error(
        `Homebrew caveats 禁止包含 NUL/CR 或独立 EOS 终止行 (${spec.formula})`,
      );
    }
    // 使用单引号 Heredoc <<~'EOS' 彻底禁用 Ruby #{}/#@/#$ 表达式插值与反斜杠转义
    lines.push('', '  def caveats', "    <<~'EOS'");
    for (const caveatLine of spec.caveats.split('\n')) {
      lines.push(caveatLine === '' ? '' : `      ${caveatLine}`);
    }
    lines.push('    EOS', '  end');
  }

  lines.push(
    '',
    '  test do',
    `    assert_equal version.to_s, shell_output("#{bin}/${binName} --version").strip`,
    `    assert_match "${testMatch}", shell_output("#{bin}/${binName} --help --lang en")`,
    '  end',
    'end',
    '',
  );

  return lines.join('\n');
}

/** 渲染 `iyowei/homebrew-tap` 仓库根目录 README.md */
export function renderTapReadme(
  formulas: readonly HomebrewFormulaSpec[],
  tapRepo: string = DEFAULT_TAP_REPO,
): string {
  const tapOwner = tapRepo.split('/')[0] || 'iyowei';
  const tapShort = tapRepo.replace(/\/homebrew-/, '/');
  const sorted = [...formulas].sort((a, b) =>
    a.formula.localeCompare(b.formula),
  );
  const rows = sorted.map(
    (f) =>
      `| [\`${f.formula}\`](${f.homepage}) | \`${f.version}\` | ${f.macosOnly ? 'macOS' : 'macOS / Linux'} | ${f.desc} |`,
  );
  const installLines = sorted.map(
    (f) => `brew install ${tapShort}/${f.formula}`,
  );

  return [
    `# ${tapRepo}`,
    '',
    `Official Homebrew tap for tools published by [${tapOwner}](https://github.com/${tapOwner}).`,
    '',
    '## Quick Install',
    '',
    '```shell',
    `brew tap ${tapShort}`,
    ...installLines,
    '```',
    '',
    '## Available Formulas',
    '',
    '| Formula | Version | Platforms | Description |',
    '| --- | --- | --- | --- |',
    ...rows,
    '',
    '## Upgrade',
    '',
    '```shell',
    'brew update',
    `brew upgrade ${sorted.map((f) => `${tapShort}/${f.formula}`).join(' ')}`,
    '```',
    '',
  ].join('\n');
}

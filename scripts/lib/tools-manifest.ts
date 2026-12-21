/**
 * 仓内 CLI 工具单一事实清单 (`tools.manifest.json`) 读取与强类型校验器。
 * 供 `scripts/sync-tools.ts`、`scripts/new-tool.ts`、`scripts/lib/homebrew-formula-core.ts`
 * 与 `scripts/install.test.ts` 共用, 消除新增工具时的多点手工登记摩擦。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

export type SupportedPlatform = 'darwin' | 'linux' | 'win32';

export type ToolRuntime = 'bun' | 'native-binary';

export type HomebrewBundleMode = 'npm-tarball' | 'offline-bundle';

export interface ToolHomebrewSpec {
  desc: string;
  macosOnly?: boolean;
  caveats?: string;
  testHelpMatch?: string;
  /** Homebrew 分发包形态: 默认 'npm-tarball' (直用 npm .tgz); 'offline-bundle' 为依赖离线自包含包 */
  bundleMode?: HomebrewBundleMode;
  /**
   * 允许携带原生预编译二进制的 npm scope (仅 `offline-bundle` 有效, 如 sharp 的 `@img`):
   * 捆绑包按 Homebrew 支持的平台 (macOS / Linux × arm64 / x64) 补装并合并这些 scope 下的平台包,
   * 公式安装时按 `os` / `cpu` 字段仅保留本机匹配项; 其余目录仍严格审计 (零原生二进制)。
   */
  nativeScopes?: string[];
}

export interface ToolManifestEntry {
  id: string;
  bin: string;
  runtime?: ToolRuntime;
  package: string;
  apiPackage?: string;
  cliDir: string;
  apiDir?: string;
  envPrefix: string;
  aliases: string[];
  platforms: SupportedPlatform[];
  entryFile: string;
  distFile: string;
  descZh: string;
  descEn: string;
  menuDescZh?: string;
  menuDescEn?: string;
  windowsDescZh?: string;
  windowsDescEn?: string;
  windowsMenuDescZh?: string;
  windowsMenuDescEn?: string;
  unsupportedOsReasonZh?: string;
  unsupportedOsReasonEn?: string;
  homebrew?: ToolHomebrewSpec;
}

export interface ToolsManifest {
  schemaVersion: 1;
  repo: string;
  defaultBranch: string;
  tools: ToolManifestEntry[];
}

export const TOOLS_MANIFEST_FILENAME = 'tools.manifest.json';
const VALID_PLATFORMS = new Set<string>(['darwin', 'linux', 'win32']);
const DEFAULT_ROOT = resolve(import.meta.dir, '../..');

const CONTROL_OR_NEWLINE_RE = /[\0\r\n]/;
const NPM_PACKAGE_RE = /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;
const SAFE_REPO_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*\/[A-Za-z0-9][A-Za-z0-9._-]*$/;

function isSafeRelPath(v: string): boolean {
  return (
    /^[A-Za-z0-9._-]+(?:\/[A-Za-z0-9._-]+)*$/.test(v) &&
    !v.split('/').some((seg) => seg === '.' || seg === '..')
  );
}

function assertNonEmptyString(
  obj: Record<string, unknown>,
  field: string,
  label: string,
): string {
  const value = obj[field];
  if (typeof value !== 'string' || value.trim() === '') {
    throw new Error(`${label} 缺少非空字符串字段 "${field}"`);
  }
  if (CONTROL_OR_NEWLINE_RE.test(value)) {
    throw new Error(`${label}.${field} 禁止包含换行符或 NUL 字符`);
  }
  return value.trim();
}

/** 校验 `homebrew.nativeScopes` (非空 npm scope 数组, 且仅允许与 `offline-bundle` 同用) */
function parseNativeScopes(
  hb: Record<string, unknown>,
  bundleMode: HomebrewBundleMode | undefined,
  label: string,
): string[] | undefined {
  const raw = hb.nativeScopes;
  if (raw === undefined) return undefined;
  if (
    !Array.isArray(raw) ||
    raw.length === 0 ||
    !raw.every(
      (scope) =>
        typeof scope === 'string' && /^@[a-z0-9][a-z0-9._-]*$/.test(scope),
    )
  ) {
    throw new Error(
      `${label}.homebrew.nativeScopes 必须是非空的 npm scope 数组 (如 ["@img"])`,
    );
  }
  if (bundleMode !== 'offline-bundle') {
    throw new Error(
      `${label}.homebrew.nativeScopes 仅允许与 bundleMode: "offline-bundle" 同用`,
    );
  }
  return [...(raw as string[])];
}

function parseEntry(raw: unknown, idx: number): ToolManifestEntry {
  const label = `tools[${idx}]`;
  if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error(`${label} 必须为对象`);
  }
  const o = raw as Record<string, unknown>;
  const id = assertNonEmptyString(o, 'id', label);
  if (!/^[a-z0-9][a-z0-9-]*$/.test(id) || id.length > 32) {
    throw new Error(`${label}.id 非法或超长 (上限 32 字符): "${id}"`);
  }
  const bin = assertNonEmptyString(o, 'bin', label);
  if (!/^[a-z0-9][a-z0-9-]*$/.test(bin) || bin.length > 32) {
    throw new Error(
      `${label}.bin 必须为安全小写命令名标识 (仅小写字母/数字/连字符, 上限 32 字符): "${bin}"`,
    );
  }
  if (bin !== id) {
    throw new Error(
      `${label}.bin ("${bin}") 必须与 ${label}.id ("${id}") 一致以对齐独立安装标记校验`,
    );
  }
  let runtime: ToolRuntime | undefined;
  if (o.runtime !== undefined) {
    if (o.runtime !== 'bun' && o.runtime !== 'native-binary') {
      throw new Error(
        `${label}.runtime 仅支持 "bun" 或 "native-binary": "${String(o.runtime)}"`,
      );
    }
    runtime = o.runtime;
  }
  const pkg = assertNonEmptyString(o, 'package', label);
  if (!NPM_PACKAGE_RE.test(pkg)) {
    throw new Error(`${label}.package 必须为合法包名: "${pkg}"`);
  }
  const cliDir = assertNonEmptyString(o, 'cliDir', label);
  if (!isSafeRelPath(cliDir)) {
    throw new Error(`${label}.cliDir 必须为安全相对路径: "${cliDir}"`);
  }
  const envPrefix = assertNonEmptyString(o, 'envPrefix', label);
  if (!/^[A-Z][A-Z0-9_]*$/.test(envPrefix)) {
    throw new Error(
      `${label}.envPrefix 必须为全大写下划线标识: "${envPrefix}"`,
    );
  }
  const entryFile =
    runtime === 'native-binary' && o.entryFile === undefined
      ? bin
      : assertNonEmptyString(o, 'entryFile', label);
  if (!isSafeRelPath(entryFile)) {
    throw new Error(`${label}.entryFile 必须为安全相对路径: "${entryFile}"`);
  }
  const distFile =
    runtime === 'native-binary' && o.distFile === undefined
      ? bin
      : assertNonEmptyString(o, 'distFile', label);
  if (!isSafeRelPath(distFile)) {
    throw new Error(`${label}.distFile 必须为安全相对路径: "${distFile}"`);
  }
  const descZh = assertNonEmptyString(o, 'descZh', label);
  const descEn = assertNonEmptyString(o, 'descEn', label);

  if (!Array.isArray(o.aliases) || o.aliases.length === 0) {
    throw new Error(`${label}.aliases 必须为非空字符串数组`);
  }
  const aliases = o.aliases.map((item, i) => {
    if (
      typeof item !== 'string' ||
      CONTROL_OR_NEWLINE_RE.test(item) ||
      !/^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/.test(item.trim())
    ) {
      throw new Error(
        `${label}.aliases[${i}] 必须为安全工具名或 scoped 包名标识: "${String(item)}"`,
      );
    }
    return item.trim();
  });

  if (!Array.isArray(o.platforms) || o.platforms.length === 0) {
    throw new Error(`${label}.platforms 必须为非空平台数组`);
  }
  const platforms = o.platforms.map((item, i) => {
    if (typeof item !== 'string' || !VALID_PLATFORMS.has(item)) {
      throw new Error(`${label}.platforms[${i}] 非法平台: "${String(item)}"`);
    }
    return item as SupportedPlatform;
  });

  const optStr = (k: string): string | undefined => {
    const val = o[k];
    if (typeof val !== 'string' || val.trim() === '') return undefined;
    if (CONTROL_OR_NEWLINE_RE.test(val)) {
      throw new Error(`${label}.${k} 禁止包含换行符或 NUL 字符`);
    }
    return val.trim();
  };

  let homebrew: ToolHomebrewSpec | undefined;
  if (o.homebrew !== undefined) {
    if (
      o.homebrew === null ||
      typeof o.homebrew !== 'object' ||
      Array.isArray(o.homebrew)
    ) {
      throw new Error(`${label}.homebrew 必须为对象`);
    }
    const hb = o.homebrew as Record<string, unknown>;
    let caveats: string | undefined;
    if (typeof hb.caveats === 'string' && hb.caveats.trim() !== '') {
      if (
        /[\0\r]/.test(hb.caveats) ||
        hb.caveats.split('\n').some((line) => line.trim() === 'EOS')
      ) {
        throw new Error(
          `${label}.homebrew.caveats 禁止包含 NUL/CR 或独立 EOS 终止行`,
        );
      }
      caveats = hb.caveats;
    }
    let testHelpMatch: string | undefined;
    if (
      typeof hb.testHelpMatch === 'string' &&
      hb.testHelpMatch.trim() !== ''
    ) {
      if (CONTROL_OR_NEWLINE_RE.test(hb.testHelpMatch)) {
        throw new Error(
          `${label}.homebrew.testHelpMatch 禁止包含换行符或 NUL 字符`,
        );
      }
      testHelpMatch = hb.testHelpMatch.trim();
    }
    let bundleMode: HomebrewBundleMode | undefined;
    if (hb.bundleMode !== undefined) {
      if (
        hb.bundleMode !== 'npm-tarball' &&
        hb.bundleMode !== 'offline-bundle'
      ) {
        throw new Error(
          `${label}.homebrew.bundleMode 仅支持 "npm-tarball" 或 "offline-bundle": "${String(hb.bundleMode)}"`,
        );
      }
      bundleMode = hb.bundleMode;
    }
    const nativeScopes = parseNativeScopes(hb, bundleMode, label);
    homebrew = {
      desc: assertNonEmptyString(hb, 'desc', `${label}.homebrew`),
      ...(typeof hb.macosOnly === 'boolean' ? { macosOnly: hb.macosOnly } : {}),
      ...(caveats !== undefined ? { caveats } : {}),
      ...(testHelpMatch !== undefined ? { testHelpMatch } : {}),
      ...(bundleMode !== undefined ? { bundleMode } : {}),
      ...(nativeScopes !== undefined ? { nativeScopes } : {}),
    };
  }

  const apiPackage = optStr('apiPackage');
  if (apiPackage !== undefined && !NPM_PACKAGE_RE.test(apiPackage)) {
    throw new Error(`${label}.apiPackage 必须为合法 npm 包名: "${apiPackage}"`);
  }
  const apiDir = optStr('apiDir');
  if (apiDir !== undefined && !isSafeRelPath(apiDir)) {
    throw new Error(`${label}.apiDir 必须为安全相对路径: "${apiDir}"`);
  }

  return {
    id,
    bin,
    ...(runtime !== undefined ? { runtime } : {}),
    package: pkg,
    ...(apiPackage !== undefined ? { apiPackage } : {}),
    cliDir,
    ...(apiDir !== undefined ? { apiDir } : {}),
    envPrefix,
    aliases,
    platforms,
    entryFile,
    distFile,
    descZh,
    descEn,
    ...(optStr('menuDescZh') !== undefined
      ? { menuDescZh: optStr('menuDescZh') }
      : {}),
    ...(optStr('menuDescEn') !== undefined
      ? { menuDescEn: optStr('menuDescEn') }
      : {}),
    ...(optStr('windowsDescZh') !== undefined
      ? { windowsDescZh: optStr('windowsDescZh') }
      : {}),
    ...(optStr('windowsDescEn') !== undefined
      ? { windowsDescEn: optStr('windowsDescEn') }
      : {}),
    ...(optStr('windowsMenuDescZh') !== undefined
      ? { windowsMenuDescZh: optStr('windowsMenuDescZh') }
      : {}),
    ...(optStr('windowsMenuDescEn') !== undefined
      ? { windowsMenuDescEn: optStr('windowsMenuDescEn') }
      : {}),
    ...(optStr('unsupportedOsReasonZh') !== undefined
      ? { unsupportedOsReasonZh: optStr('unsupportedOsReasonZh') }
      : {}),
    ...(optStr('unsupportedOsReasonEn') !== undefined
      ? { unsupportedOsReasonEn: optStr('unsupportedOsReasonEn') }
      : {}),
    ...(homebrew !== undefined ? { homebrew } : {}),
  };
}

/** 校验并解析 tools.manifest.json 原始对象 */
export function parseToolsManifest(raw: unknown): ToolsManifest {
  if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error(`${TOOLS_MANIFEST_FILENAME} 根节点必须为对象`);
  }
  const o = raw as Record<string, unknown>;
  if (o.schemaVersion !== 1) {
    throw new Error(
      `${TOOLS_MANIFEST_FILENAME} 不支持的 schemaVersion: ${String(o.schemaVersion)}`,
    );
  }
  const repo = assertNonEmptyString(o, 'repo', TOOLS_MANIFEST_FILENAME);
  if (!SAFE_REPO_RE.test(repo) || repo.includes('..')) {
    throw new Error(
      `${TOOLS_MANIFEST_FILENAME}.repo 必须为安全 owner/name 格式: "${repo}"`,
    );
  }
  const defaultBranch = assertNonEmptyString(
    o,
    'defaultBranch',
    TOOLS_MANIFEST_FILENAME,
  );
  if (
    !/^[A-Za-z0-9._/-]+$/.test(defaultBranch) ||
    defaultBranch.startsWith('-') ||
    defaultBranch.includes('..')
  ) {
    throw new Error(
      `${TOOLS_MANIFEST_FILENAME}.defaultBranch 含非法字符: "${defaultBranch}"`,
    );
  }
  if (!Array.isArray(o.tools)) {
    throw new Error(`${TOOLS_MANIFEST_FILENAME}.tools 必须为数组`);
  }
  const tools = o.tools.map((entry, idx) => parseEntry(entry, idx));

  const seenIds = new Set<string>();
  const seenBins = new Set<string>();
  const seenPrefixes = new Set<string>();
  const seenPackages = new Set<string>();
  const seenCliDirs = new Set<string>();
  const seenAliases = new Set<string>();
  for (const t of tools) {
    if (seenIds.has(t.id)) throw new Error(`重复的工具 id: ${t.id}`);
    if (seenBins.has(t.bin)) throw new Error(`重复的命令名 bin: ${t.bin}`);
    if (seenPrefixes.has(t.envPrefix)) {
      throw new Error(`重复的环境变量前缀 envPrefix: ${t.envPrefix}`);
    }
    if (seenPackages.has(t.package)) {
      throw new Error(`重复的包名 package: ${t.package}`);
    }
    if (seenCliDirs.has(t.cliDir)) {
      throw new Error(`重复的目录 cliDir: ${t.cliDir}`);
    }
    for (const alias of t.aliases) {
      if (seenAliases.has(alias)) {
        throw new Error(`重复的工具别名 alias: ${alias}`);
      }
      seenAliases.add(alias);
    }
    seenIds.add(t.id);
    seenBins.add(t.bin);
    seenPrefixes.add(t.envPrefix);
    seenPackages.add(t.package);
    seenCliDirs.add(t.cliDir);
  }

  return { schemaVersion: 1, repo, defaultBranch, tools };
}

/** 读取仓库根的 `tools.manifest.json`; 若不存在返回 null */
export function tryLoadToolsManifest(
  repoRoot: string = DEFAULT_ROOT,
): ToolsManifest | null {
  const path = join(repoRoot, TOOLS_MANIFEST_FILENAME);
  if (!existsSync(path)) return null;
  const raw: unknown = JSON.parse(readFileSync(path, 'utf8'));
  return parseToolsManifest(raw);
}

/** 读取并强制要求 `tools.manifest.json` 存在 */
export function loadToolsManifest(
  repoRoot: string = DEFAULT_ROOT,
): ToolsManifest {
  const manifest = tryLoadToolsManifest(repoRoot);
  if (manifest === null) {
    throw new Error(`缺少 ${join(repoRoot, TOOLS_MANIFEST_FILENAME)}`);
  }
  return manifest;
}

/** 是否仅支持 macOS */
export function isMacOsOnlyTool(tool: ToolManifestEntry): boolean {
  return tool.platforms.length === 1 && tool.platforms[0] === 'darwin';
}

/** 是否支持 Windows */
export function supportsWindowsTool(tool: ToolManifestEntry): boolean {
  return tool.platforms.includes('win32');
}

/** 是否为纯原生二进制 Rust CLI 通道 (`runtime === "native-binary"`) */
export function isNativeBinaryTool(tool: ToolManifestEntry): boolean {
  return tool.runtime === 'native-binary';
}

/**
 * 配置无损自动迁移 (`v1 -> v2` 与旧路径 `sweep-node-modules/config.json -> sweep/config.json`)。
 * 设计见 packages/sweep/docs/adrs/0022-config-v2-presets-and-rules.md 与 0024-cli-init-migrate-and-summary-display.md。
 * 上下游: 依赖 config / config-validate / guard (`firstSymlinkOnTarget`) / errors; 供 sweep-cli 的 migrate-cli 调度。
 * 核心红线:
 * 1. 写盘前必检目标与备份路径符号链接锚点 (BC-40), 并在源目录以 `wx` 创建 `<源文件名>.YYYYMMDD_HHMMSS.modified` 备份 (失败即中止);
 * 2. 100% 无损等价升版: v1 仅映射为 `presets: { node: {} }`, 严禁替用户悄悄激活其余 5 个预设;
 * 3. 含未知字段 / 未来版本 / 结构损坏时一律返回 `state: 'unsupported'`, 绝不静默丢字段 (由 CLI 在非 TTY 下拒跑)。
 */
import { randomBytes } from 'node:crypto';
import { lstat, mkdir, readFile, unlink, writeFile } from 'node:fs/promises';
import { dirname, posix, win32 } from 'node:path';

import type { PresetName } from './codes.ts';
import { parseV2ConfigObject } from './config-validate.ts';
import {
  CONFIG_VERSION,
  type Config,
  DEFAULT_EXCLUDE,
  type ResolvedConfigPath,
  type StoredConfigV2,
  resolveDefaultRoot,
  resolveLegacyConfigPath,
} from './config.ts';
import { SweepError } from './errors.ts';
import {
  inspectConfigPathChain,
  normalizeSafeConfigPath,
  renameFileWithWinRetry,
} from './guard-device.ts';
import {
  anchorChainPaths,
  firstSymlinkOnTarget,
  nativeStyle,
} from './guard.ts';
import { type SweepLocale, loc } from './locale.ts';

/** v1 迁移后以中性提示告知用户的新增可用预设列表 (绝不替用户自动开启) */
export const NEW_PRESET_HINTS: readonly PresetName[] = Object.freeze([
  'rust',
  'python',
  'java',
  'cpp',
  'os-junk',
]);

/** v1 配置允许出现的全部合法键 (出现此外键即判定非 100% 无损) */
const V1_ALLOWED_KEYS = new Set(['version', 'roots', 'exclude', 'include']);

/** 迁移候选分析结果 */
export type MigrationDetection =
  | { state: 'none' }
  | {
      state: 'migratable';
      /** 迁移源文件路径 (旧路径或当前路径) */
      sourcePath: string;
      /** 迁移后落盘路径 */
      targetPath: string;
      /** 是否来自旧 `sweep-node-modules/config.json` 路径 */
      fromLegacyPath: boolean;
      /** 原文件完整文本 (用于原样写入备份) */
      rawSource: string;
      /** 100% 无损等价升版标志 */
      lossless: true;
      /** 将落盘的 v2 序列化对象 */
      stored: StoredConfigV2;
      /** 归一化后的 v2 配置对象 */
      config: Config;
      /** 源配置是否显式写了 exclude */
      excludeExplicit: boolean;
    }
  | {
      state: 'unsupported';
      sourcePath: string;
      targetPath: string;
      fromLegacyPath: boolean;
      reason: string;
    };

/** 迁移执行完成结果 */
export interface MigrationApplied {
  sourcePath: string;
  targetPath: string;
  backupPath: string;
  fromLegacyPath: boolean;
  stored: StoredConfigV2;
  config: Config;
  excludeExplicit: boolean;
  newAvailablePresets: readonly PresetName[];
}

/** 格式化强制备份时间戳: `YYYYMMDD_HHMMSS` */
export function formatBackupTimestamp(date: Date = new Date()): string {
  const pad = (n: number): string => String(n).padStart(2, '0');
  return (
    `${date.getFullYear()}${pad(date.getMonth() + 1)}${pad(date.getDate())}` +
    `_${pad(date.getHours())}${pad(date.getMinutes())}${pad(date.getSeconds())}`
  );
}

/** 提取跨平台配置文件基名 (识别反斜杠与盘符前缀, 空名回退 config.json) */
function extractConfigBasename(filePath: string): string {
  const raw =
    filePath.includes('\\') || /^[A-Za-z]:/.test(filePath)
      ? win32.basename(filePath)
      : posix.basename(filePath);
  return raw || 'config.json';
}

/** 计算写前备份路径: 在源配置目录创建 `<源文件名>.YYYYMMDD_HHMMSS.modified` (原样保留源路径分隔符) */
export function buildMigrationBackupPath(
  sourcePath: string,
  date: Date = new Date(),
): string {
  const baseName = extractConfigBasename(sourcePath);
  const fileName = `${baseName}.${formatBackupTimestamp(date)}.modified`;
  const lastSep = Math.max(
    sourcePath.lastIndexOf('/'),
    sourcePath.lastIndexOf('\\'),
  );
  if (lastSep === -1) {
    const drivePrefix = /^[A-Za-z]:/.exec(sourcePath)?.[0] ?? '';
    return `${drivePrefix}${fileName}`;
  }
  return `${sourcePath.slice(0, lastSep + 1)}${fileName}`;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isStringArray(
  value: unknown,
  requireNonEmptyItems: boolean,
): value is string[] {
  if (!Array.isArray(value)) return false;
  return value.every(
    (item) =>
      typeof item === 'string' && (!requireNonEmptyItems || item.trim() !== ''),
  );
}

/**
 * 将 v1 配置对象做 100% 无损等价转换到 v2:
 * - 仅接受 `{ version?: 1, roots: string[], exclude?: string[], include?: string[] }`;
 * - `presets` 严格等价映射为 `{ node: {} }`, 绝不悄悄启用任何新预设;
 * - 发现未知字段或类型不符时返回 `{ ok: false, reason }` (拒作无损自动迁移)。
 *
 * ### 数据流转示例
 * - Input: `{ roots: ['/work'], include: ['app'] }` (合法 v1, 省略 exclude)
 * - 流程: 校验仅含 V1_ALLOWED_KEYS -> 构造 `stored` (`version: 2`, `presets: { node: {} }`, `rules: []`) -> `parseV2ConfigObject` 归一化 (补 32 项 `DEFAULT_EXCLUDE`)
 * - Output: `{ ok: true, stored: { version: 2, roots: ['/work'], include: ['app'], presets: { node: {} }, rules: [] }, config, excludeExplicit: false }`
 * - Input (非无损): `{ roots: ['/work'], customFlag: true }` -> Output: `{ ok: false, reason: '包含无法自动无损迁移的未知字段: customFlag' }`
 */
export function convertV1ToV2(
  raw: unknown,
  homedir?: string,
  locale?: SweepLocale,
):
  | {
      ok: true;
      stored: StoredConfigV2;
      config: Config;
      excludeExplicit: boolean;
    }
  | { ok: false; reason: string } {
  const fail = (zh: string, en: string): { ok: false; reason: string } => ({
    ok: false,
    reason: loc(locale, zh, en),
  });
  if (!isPlainRecord(raw)) {
    return fail(
      '配置顶层不是 JSON 对象, 无法无损迁移',
      'configuration root is not a JSON object; cannot migrate losslessly',
    );
  }
  const unknownKeys = Object.keys(raw).filter((k) => !V1_ALLOWED_KEYS.has(k));
  if (unknownKeys.length > 0) {
    return fail(
      `包含无法自动无损迁移的未知字段: ${unknownKeys.join(', ')}`,
      `contains unknown fields that cannot be migrated losslessly: ${unknownKeys.join(', ')}`,
    );
  }
  if (raw.version !== undefined && raw.version !== 1) {
    return fail(
      `不支持自动迁移的配置版本: version=${String(raw.version)}`,
      `configuration version is not supported for auto-migration: version=${String(raw.version)}`,
    );
  }
  if (!isStringArray(raw.roots, true) || raw.roots.length === 0) {
    return fail(
      'v1 配置缺少非空字符串数组 roots, 无法无损迁移',
      'v1 configuration is missing a non-empty string array roots; cannot migrate losslessly',
    );
  }
  if (raw.exclude !== undefined && !isStringArray(raw.exclude, false)) {
    return fail(
      'v1 配置的 exclude 必须是字符串数组',
      "v1 configuration 'exclude' must be an array of strings",
    );
  }
  if (raw.include !== undefined && !isStringArray(raw.include, false)) {
    return fail(
      'v1 配置的 include 必须是字符串数组',
      "v1 configuration 'include' must be an array of strings",
    );
  }

  const stored: StoredConfigV2 = {
    version: CONFIG_VERSION,
    roots: [...raw.roots],
    ...(raw.exclude !== undefined ? { exclude: [...raw.exclude] } : {}),
    ...(raw.include !== undefined ? { include: [...raw.include] } : {}),
    presets: { node: {} },
    rules: [],
  };

  const parsed = parseV2ConfigObject(
    stored,
    resolveDefaultRoot(homedir),
    DEFAULT_EXCLUDE,
    locale,
  );
  if (!parsed.ok) {
    return { ok: false, reason: parsed.failure.message };
  }
  const { excludeExplicit, ...config } = parsed.value;
  return { ok: true, stored, config, excludeExplicit };
}

async function fileExists(path: string): Promise<boolean> {
  try {
    await lstat(path);
    return true;
  } catch {
    return false;
  }
}

export interface DetectMigrationOptions {
  platform?: string;
  homedir?: string;
  env?: Record<string, string | undefined>;
  /** 文案语言 (缺省 `'zh'`) */
  locale?: SweepLocale;
}

/**
 * 检测是否需要触发自动迁移:
 * 1. 目标路径已存在: 若已是 v2 或读取/JSON 损坏返 `{ state: 'none' }` (交给常规 loadConfig 报错);
 *    若 `version > 2` 返 `unsupported`; 若为 v1 则经 `convertV1ToV2` 判 `migratable` 或 `unsupported`;
 * 2. 来源为 `platform-default` 且目标路径不存在, 但旧路径 `sweep-node-modules/config.json` 存在:
 *    旧文件为合法 v1 或合法 v2 均返 `migratable`, 损坏或非法则返 `unsupported`。
 *
 * ### 数据流转示例
 * - 新路径缺失 + `source === 'platform-default'` + 旧路径存在 v1 -> 读旧文件 -> `convertV1ToV2` 通过 -> `{ state: 'migratable', fromLegacyPath: true, sourcePath: legacy, targetPath: resolved.path, ... }`
 * - 新路径存在 v2 -> 直接放行 -> `{ state: 'none' }`
 * - 新路径存在 `version: 9` -> 高于当前版本 -> `{ state: 'unsupported', reason: '配置版本 v9 高于当前工具支持的版本 v2...' }`
 */
export async function detectMigration(
  resolved: ResolvedConfigPath,
  options: DetectMigrationOptions = {},
): Promise<MigrationDetection> {
  const locale = options.locale;
  const style = nativeStyle();
  const isWin32 = style.name === 'win32';
  const inspectPath = (p: string): Promise<string | null> =>
    inspectConfigPathChain(p, anchorChainPaths(p, style), isWin32, locale);
  const rawTarget = resolved.path.trim();
  const targetUnsafe = rawTarget === '' ? null : await inspectPath(rawTarget);
  const effectiveTarget =
    rawTarget === '' ? '' : normalizeSafeConfigPath(rawTarget, isWin32);
  let targetPath = effectiveTarget || resolved.path;
  let sourcePath = targetPath;
  let fromLegacyPath = false;

  const unsupported = (reason: string): MigrationDetection => ({
    state: 'unsupported',
    sourcePath,
    targetPath,
    fromLegacyPath,
    reason,
  });
  const migratable = (
    rawSource: string,
    stored: StoredConfigV2,
    config: Config,
    excludeExplicit: boolean,
  ): MigrationDetection => ({
    state: 'migratable',
    sourcePath,
    targetPath,
    fromLegacyPath,
    rawSource,
    lossless: true,
    stored,
    config,
    excludeExplicit,
  });

  const existsEither = async (raw: string, eff: string): Promise<boolean> =>
    (await fileExists(raw)) || (eff !== raw && (await fileExists(eff)));

  if (
    targetUnsafe !== null &&
    (await existsEither(rawTarget, effectiveTarget))
  ) {
    sourcePath = rawTarget;
    targetPath = rawTarget;
    return unsupported(targetUnsafe);
  }

  const targetExists =
    targetUnsafe === null &&
    effectiveTarget !== '' &&
    (await fileExists(effectiveTarget));

  if (!targetExists) {
    if (resolved.source !== 'platform-default') return { state: 'none' };
    const rawLegacy = resolveLegacyConfigPath(options).trim();
    if (rawLegacy === '') return { state: 'none' };
    const legacyUnsafe = await inspectPath(rawLegacy);
    const effectiveLegacy = normalizeSafeConfigPath(rawLegacy, isWin32);
    if (
      legacyUnsafe !== null &&
      (await existsEither(rawLegacy, effectiveLegacy))
    ) {
      sourcePath = rawLegacy;
      fromLegacyPath = true;
      return unsupported(legacyUnsafe);
    }
    if (legacyUnsafe !== null || !(await fileExists(effectiveLegacy))) {
      return { state: 'none' };
    }
    sourcePath = effectiveLegacy;
    fromLegacyPath = true;
    if (targetUnsafe !== null) {
      targetPath = rawTarget;
      return unsupported(targetUnsafe);
    }
  }

  const unsafeReason = await inspectPath(sourcePath);
  if (unsafeReason !== null) return unsupported(unsafeReason);

  const legacyErr = (zh: string, en: string): MigrationDetection =>
    fromLegacyPath ? unsupported(loc(locale, zh, en)) : { state: 'none' };

  let rawSource: string;
  try {
    rawSource = await readFile(sourcePath, 'utf8');
  } catch (error) {
    const msg = (error as Error).message;
    return legacyErr(
      `旧配置不可读: ${msg}`,
      `legacy configuration is unreadable: ${msg}`,
    );
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(rawSource);
  } catch (error) {
    // 若在当前路径且 JSON 损坏, 交给后续常规 loadConfig 报 CONFIG_CORRUPT_JSON
    const msg = (error as Error).message;
    return legacyErr(
      `旧配置不是合法 JSON: ${msg}`,
      `legacy configuration is not valid JSON: ${msg}`,
    );
  }

  if (!isPlainRecord(parsedJson)) {
    return legacyErr(
      '旧配置顶层不是 JSON 对象, 无法无损迁移',
      'legacy configuration root is not a JSON object; cannot migrate losslessly',
    );
  }

  if (parsedJson.version === CONFIG_VERSION) {
    if (!fromLegacyPath) return { state: 'none' };
    // 旧路径已是 v2 (罕见): 校验合法后同样可迁移复制到新路径
    const v2 = parseV2ConfigObject(
      parsedJson,
      resolveDefaultRoot(options.homedir),
      DEFAULT_EXCLUDE,
      locale,
    );
    if (!v2.ok) return unsupported(v2.failure.message);
    const { excludeExplicit, ...config } = v2.value;
    const stored: StoredConfigV2 = {
      version: 2,
      roots: [...config.roots],
      ...(excludeExplicit ? { exclude: [...config.exclude] } : {}),
      ...(config.include.length > 0 ? { include: [...config.include] } : {}),
      presets: config.presets,
      rules: config.rules,
    };
    return migratable(rawSource, stored, config, excludeExplicit);
  }

  if (
    typeof parsedJson.version === 'number' &&
    parsedJson.version > CONFIG_VERSION
  ) {
    return unsupported(
      loc(
        locale,
        `配置版本 v${parsedJson.version} 高于当前工具支持的版本 v${CONFIG_VERSION}, 无法自动迁移`,
        `configuration version v${parsedJson.version} is newer than supported v${CONFIG_VERSION}; cannot auto-migrate`,
      ),
    );
  }

  const converted = convertV1ToV2(parsedJson, options.homedir, locale);
  if (!converted.ok) return unsupported(converted.reason);
  return migratable(
    rawSource,
    converted.stored,
    converted.config,
    converted.excludeExplicit,
  );
}

export interface ApplyMigrationOptions {
  now?: () => Date;
  /** 文案语言 (缺省 `'zh'`) */
  locale?: SweepLocale;
}

const WRITE_OPTS = { encoding: 'utf8', flag: 'wx', mode: 0o600 } as const;

/**
 * 执行无损配置迁移:
 * 1. 对目标与备份路径均执行写入侧符号链接锚点安全检查 (BC-40);
 * 2. 先在源配置目录以 `wx` 排他创建 `<源文件名>.YYYYMMDD_HHMMSS.modified` 备份 (失败即停写);
 * 3. 写入等价 v2 配置到目标路径并返回摘要 (含 5 个可自选启用的 `NEW_PRESET_HINTS`)。
 *
 * ### 数据流转示例
 * - Input: `plan` (`state: 'migratable'`, `sourcePath: '.../sweep-node-modules/config.json'`, `targetPath: '.../sweep/config.json'`)
 * - 流程: `firstSymlinkOnTarget(targetPath)` -> `firstSymlinkOnTarget(backupPath)` -> `writeFile(backupPath, rawSource, { flag: 'wx' })` -> `writeFile(targetPath, JSON(stored))`
 * - Output: `{ sourcePath, targetPath, backupPath, fromLegacyPath: true, stored, config, excludeExplicit, newAvailablePresets: ['rust', 'python', 'java', 'cpp', 'os-junk'] }`
 */
export async function applyMigration(
  plan: Extract<MigrationDetection, { state: 'migratable' }>,
  options: ApplyMigrationOptions = {},
): Promise<MigrationApplied> {
  const locale = options.locale;
  const backupPath = buildMigrationBackupPath(
    plan.sourcePath,
    options.now?.() ?? new Date(),
  );
  const anchors: [
    string,
    string,
    string,
    { path: string; backupPath?: string },
  ][] = [
    [plan.sourcePath, '源配置路径', 'source config', { path: plan.targetPath }],
    [
      plan.targetPath,
      '目标配置路径',
      'target config',
      { path: plan.targetPath },
    ],
    [
      backupPath,
      '备份路径',
      'backup path',
      { path: plan.targetPath, backupPath },
    ],
  ];
  for (const [p, zhRole, enRole, details] of anchors) {
    const link = await firstSymlinkOnTarget(p);
    if (link !== null) {
      throw new SweepError(
        'CONFIG_MIGRATION_FAILED',
        loc(
          locale,
          `配置迁移被拒: ${zhRole}锚点链包含符号链接 (${link})`,
          `Configuration migration rejected: ${enRole} anchor chain contains a symlink (${link})`,
        ),
        details,
      );
    }
  }

  // 强制写前备份 (wx 防覆盖已有备份; 显式 0600; 失败立即中止, 绝不覆写原配置)
  try {
    await mkdir(dirname(backupPath), { recursive: true });
    await writeFile(backupPath, plan.rawSource, WRITE_OPTS);
  } catch (error) {
    throw new SweepError(
      'CONFIG_MIGRATION_FAILED',
      loc(
        locale,
        `配置迁移中止: 创建原配置备份失败 (${backupPath}): ${(error as Error).message}`,
        `Configuration migration aborted: failed to create backup (${backupPath}): ${(error as Error).message}`,
      ),
      { path: plan.targetPath, backupPath },
      { cause: error },
    );
  }

  const tmpPath = `${plan.targetPath}.tmp.${process.pid}.${Date.now()}.${randomBytes(6).toString('hex')}`;
  try {
    await mkdir(dirname(plan.targetPath), { recursive: true });
    const tmpLink = await firstSymlinkOnTarget(tmpPath);
    if (tmpLink !== null) {
      throw new Error(
        loc(
          locale,
          `临时路径包含符号链接 (${tmpLink})`,
          `temporary path contains a symlink (${tmpLink})`,
        ),
      );
    }
    await writeFile(
      tmpPath,
      `${JSON.stringify(plan.stored, null, 2)}\n`,
      WRITE_OPTS,
    );
    await renameFileWithWinRetry(tmpPath, plan.targetPath);
  } catch (error) {
    await unlink(tmpPath).catch(() => {});
    throw new SweepError(
      'CONFIG_MIGRATION_FAILED',
      loc(
        locale,
        `配置迁移失败: 写入新配置失败 (${plan.targetPath}): ${(error as Error).message} (原配置已备份于 ${backupPath})`,
        `Configuration migration failed: failed to write new configuration (${plan.targetPath}): ${(error as Error).message} (original backed up at ${backupPath})`,
      ),
      { path: plan.targetPath, backupPath },
      { cause: error },
    );
  }

  return {
    sourcePath: plan.sourcePath,
    targetPath: plan.targetPath,
    backupPath,
    fromLegacyPath: plan.fromLegacyPath,
    stored: plan.stored,
    config: plan.config,
    excludeExplicit: plan.excludeExplicit,
    newAvailablePresets: NEW_PRESET_HINTS,
  };
}

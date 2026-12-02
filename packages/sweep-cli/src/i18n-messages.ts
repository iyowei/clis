/**
 * `@iyowei/sweep-cli` 领域告警、错误与尾部摘要的英文转换层:
 * 保持 `@iyowei/sweep` API 主包内部协议文案与金样本语料零变更, 仅在 CLI 层 `locale === 'en'` 时做精确结构化翻译。
 */
import type { Locale } from '@iyowei/cli-i18n';
import { isSweepError } from '@iyowei/sweep';

export function localizeSweepError(
  error: unknown,
  activeConfigPath: string | undefined,
  locale: Locale,
): string {
  const baseMessage = error instanceof Error ? error.message : String(error);
  if (locale === 'zh') {
    return isSweepError(error) &&
      error.code === 'INVALID_ARGUMENT' &&
      activeConfigPath !== undefined
      ? `${baseMessage} (配置: ${activeConfigPath})`
      : baseMessage;
  }
  if (!isSweepError(error)) return baseMessage;

  switch (error.code) {
    case 'CONFIG_ABSENT':
      return `Configuration file not found (${error.details?.path ?? activeConfigPath ?? 'unknown'}); please check the path`;
    case 'CONFIG_READ_FAILED':
      return `Failed to read configuration (${error.details?.path ?? activeConfigPath ?? 'unknown'})${error.details?.errno ? ` [${error.details.errno}]` : ''}`;
    case 'CONFIG_CORRUPT_JSON':
      return `Invalid JSON in configuration (${error.details?.path ?? activeConfigPath ?? 'unknown'})`;
    case 'CONFIG_CORRUPT_SHAPE':
      return `Invalid configuration field '${error.details?.field ?? 'unknown'}' in ${error.details?.path ?? activeConfigPath ?? 'config'}`;
    case 'CONFIG_NEEDS_MIGRATION':
      return `Legacy configuration v${String(error.details?.version ?? 1)} requires migration (${error.details?.path ?? ''}); run 'sweep migrate'`;
    case 'CONFIG_MIGRATION_FAILED':
      return `Configuration migration failed (${error.details?.path ?? ''})`;
    case 'INVALID_ARGUMENT':
      return activeConfigPath !== undefined
        ? `Invalid configuration argument '${error.details?.field ?? ''}' (config: ${activeConfigPath})`
        : `Invalid argument '${error.details?.field ?? ''}'`;
    case 'CANCELLED':
      return `Operation cancelled during ${error.details?.phase ?? 'execution'}`;
  }
}

export function localizePlanTrailer(
  lines: readonly string[] | undefined,
  locale: Locale,
): string[] | undefined {
  if (lines === undefined || locale === 'zh') {
    return lines === undefined ? undefined : [...lines];
  }
  return lines.map((line) => {
    const suspectMatch = /^已跳过\s+(\d+)\s+处疑似安装树/.exec(line);
    if (suspectMatch !== null) {
      return `Skipped ${suspectMatch[1]} suspect install tree(s) · Pass --force to include`;
    }
    const crossMatch = /^已跳过\s+(\d+)\s+处跨设备挂载目标/.exec(line);
    if (crossMatch !== null) {
      return `Skipped ${crossMatch[1]} cross-device mount target(s)`;
    }
    const unmeasuredMatch = /^有\s+(\d+)\s+处目标未能统计体积/.exec(line);
    if (unmeasuredMatch !== null) {
      return `${unmeasuredMatch[1]} target(s) could not be sized and will be skipped`;
    }
    return line;
  });
}

const SWEEP_REASON_RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [/^位于 (.+) 安装树目录$/, 'inside $1 install tree'],
  [
    /^父目录为 lib, 形如版本管理器的 node 安装树$/,
    'parent is lib/ (looks like a version-managed Node install tree)',
  ],
  [
    /^位于 (.+) \(家目录下的隐藏目录\)$/,
    'inside $1 (hidden directory under home)',
  ],
  [/^不存在$/, 'does not exist'],
  [/^权限不足, 无法读取$/, 'permission denied'],
  [/^不是目录$/, 'not a directory'],
  [/^符号链接层级过深$/, 'too many levels of symbolic links'],
  [/^读取失败 \(([^)]+)\)$/, 'read failed ($1)'],
  [/^读取失败$/, 'read failed'],
  [/^du 候选不可用$/, 'du unavailable'],
  [
    /^realpath 失败 \(目标不存在或不可读\)$/,
    'realpath failed (target missing or unreadable)',
  ],
  [
    /^根锚点被换位为符号链接 \(根:\s*([^;]+);\s*符号链接:\s*([^)]+)\).*$/,
    'root anchor became a symlink (root: $1; symlink: $2); configure a real path without symlinks',
  ],
  [/^目标是文件系统根本体$/, 'target is the filesystem root'],
  [/^目标是 home 本体$/, 'target is the home directory itself'],
  [
    /^realpath 后不在任何 root 之下$/,
    'resolved realpath is outside all configured roots',
  ],
  [
    /^重复目标 \(realpath 去重\)$/,
    'duplicate target (deduplicated by realpath)',
  ],
  [
    /^安全复核失败 \(目标不在任何 roots 之下\):\s*(.+)$/,
    'safety re-check failed (target outside roots): $1',
  ],
  [
    /^安全复核失败 \(根被替换为符号链接\):\s*(.+)$/,
    'safety re-check failed (root replaced by symlink): $1',
  ],
  [
    /^安全复核失败 \(路径组件被替换\):\s*(.+)$/,
    'safety re-check failed (path component replaced): $1',
  ],
  [
    /^移入回收站失败 \(([^)]+)\) \(目标:\s*([^;]+);.*$/,
    'failed to move to trash ($1) (target: $2; original kept, permanent delete refused)',
  ],
  [/^根不存在, 已跳过:\s*(.+)$/, 'Skipped missing root: $1'],
  [
    /^根不可读 \(权限不足\), 已跳过:\s*(.+)$/,
    'Skipped unreadable root (permission denied): $1',
  ],
  [/^根不是目录, 已跳过:\s*(.+)$/, 'Skipped non-directory root: $1'],
  [
    /^根不可用 \(([^)]+)\), 已跳过:\s*(.+)$/,
    'Skipped unavailable root ($1): $2',
  ],
  [/^根不可用, 已跳过:\s*(.+)$/, 'Skipped unavailable root: $1'],
  [/^目录不可读, 已跳过:\s*(.+)$/, 'Skipped unreadable directory: $1'],
  [/^跳过不可读目录:\s*(.+)$/, 'Skipped unreadable directory: $1'],
  [/^读取失败, 已跳过:\s*(.+)$/, 'Skipped unreadable path: $1'],
  [/^体积统计降级:\s*(.+)$/, 'Size measurement fallback: $1'],
  [/^跨设备跳过:\s*(.+)$/, 'Skipped cross-device target: $1'],
  [/^体积统计失败 \(未归因\):\s*(.+)$/, 'Size check failed (unattributed): $1'],
  [/^体积统计失败 \(([^)]+)\):\s*(.+)$/, 'Size check failed ($1): $2'],
  [
    /^du 输出与输入集合不符 \(([^)]+)\):\s*本批 (\d+) 个目标的体积均未采信$/,
    'du output mismatched input ($1): skipped size for $2 targets in batch',
  ],
  [
    /^([^:]+):\s*本批 (\d+) 个目标的体积均未采信$/,
    '$1: skipped size for $2 targets in batch',
  ],
  [
    /^(?:旧)?配置顶层不是 JSON 对象, 无法无损迁移$/,
    'configuration root is not a JSON object; cannot migrate losslessly',
  ],
  [
    /^包含无法自动无损迁移的未知字段:\s*(.+)$/,
    'contains unknown fields that cannot be migrated losslessly: $1',
  ],
  [
    /^不支持自动迁移的配置版本:\s*(.+)$/,
    'configuration version is not supported for auto-migration: $1',
  ],
  [
    /^v1 配置缺少非空字符串数组 roots, 无法无损迁移$/,
    'v1 configuration is missing a non-empty string array roots',
  ],
  [
    /^v1 配置的 (exclude|include) 必须是字符串数组$/,
    'v1 configuration $1 must be a string array',
  ],
  [/^旧配置不可读:\s*(.+)$/, 'legacy configuration is unreadable: $1'],
  [
    /^旧配置不是合法 JSON:\s*(.+)$/,
    'legacy configuration is not valid JSON: $1',
  ],
  [
    /^配置版本 v(\S+) 高于当前工具支持的版本 v(\S+), 无法自动迁移$/,
    'configuration version v$1 is newer than supported v$2; cannot auto-migrate',
  ],
];

export function localizeSweepReason(text: string, locale: Locale): string {
  if (locale === 'zh') return text;
  let translated = text
    .replace(/权限不足, 无法读取/g, 'permission denied')
    .replace(/符号链接层级过深/g, 'too many symlinks')
    .replace(/不存在/g, 'does not exist')
    .replace(/不是目录/g, 'not a directory')
    .replace(/du 候选不可用/g, 'du unavailable');
  for (const [pattern, replacement] of SWEEP_REASON_RULES) {
    if (pattern.test(text)) {
      return text
        .replace(pattern, replacement)
        .replace(/权限不足, 无法读取/g, 'permission denied')
        .replace(/符号链接层级过深/g, 'too many symlinks')
        .replace(/不存在/g, 'does not exist')
        .replace(/不是目录/g, 'not a directory')
        .replace(/du 候选不可用/g, 'du unavailable');
    }
  }
  return translated;
}

export function localizeSweepWarningText(
  message: string,
  locale: Locale,
): string {
  return localizeSweepReason(message, locale);
}

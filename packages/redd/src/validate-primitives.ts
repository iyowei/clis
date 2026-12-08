/**
 * 清单校验共用底层原语 (内部模块, 供 `validate.ts`、`validate-sections.ts` 与 `validate-nodes.ts` 共用, 不进入公开 `.d.ts`)。
 */
import { posix } from 'node:path';

import { type ReddLocale, loc } from './locale.ts';
import { ConfigError, type NodeOs } from './types.ts';

export const COMMON_FORBIDDEN_ABS_PREFIXES: readonly string[] = [
  '/proc',
  '/sys',
  '/dev',
  '/boot',
  '/etc',
  '/private/etc',
  '/bin',
  '/sbin',
  '/lib',
  '/lib64',
  '/usr/bin',
  '/usr/sbin',
  '/usr/lib',
  '/usr/lib64',
  '/path/to',
];

export const MACOS_FORBIDDEN_ABS_PREFIXES: readonly string[] = [
  '/System',
  '/Applications',
];

const hasDotSegment = (val: string): boolean =>
  val.split('/').some((seg) => seg === '.' || seg === '..');

/** 校验 POSIX (Linux / macOS) 节点安全绝对路径 */
export const validatePosixAbsPath = (
  val: unknown,
  safePosixRe: RegExp,
  nodeOs?: NodeOs,
  locale?: ReddLocale,
): string | null => {
  if (typeof val === 'string' && /^\/+$/.test(val)) {
    return loc(
      locale,
      "不能使用文件系统根目录 '/', 请改用数据目录 (如 /Users/...、/Volumes/...、/home/...、/opt/... 或 /var/...)",
      "cannot use filesystem root '/'; choose a data directory (e.g. /Users/..., /Volumes/..., /home/..., /opt/..., or /var/...)",
    );
  }
  if (
    typeof val !== 'string' ||
    !safePosixRe.test(val) ||
    hasPathTraversal(val) ||
    hasDotSegment(val) ||
    val.includes('CHANGE_ME')
  ) {
    return loc(
      locale,
      "必须是安全的绝对路径 (以 / 开头, 不含 '.' / '..'、空格、引号或 Shell 元字符, 且不含 CHANGE_ME)",
      "must be a safe absolute path starting with '/' (no '.' / '..', spaces, quotes, shell metacharacters, or CHANGE_ME)",
    );
  }
  const normalized = posix.normalize(val).replace(/\/+$/, '');
  const commonHit = findForbiddenAbsPrefix(
    normalized,
    COMMON_FORBIDDEN_ABS_PREFIXES,
    nodeOs === 'macos',
  );
  if (commonHit === '/path/to') {
    return loc(
      locale,
      "不能使用示例占位路径 '/path/to', 请填写真实服务器绝对路径",
      "cannot use placeholder path '/path/to'; provide a real absolute path on the target server",
    );
  }
  if (commonHit !== null) {
    return loc(
      locale,
      `不能使用受保护的系统核心目录 '${commonHit}', 请改用数据目录 (如 /Users/...、/Volumes/...、/home/...、/opt/... 或 /var/...)`,
      `cannot use protected system directory '${commonHit}'; choose a data directory (e.g. /Users/..., /Volumes/..., /home/..., /opt/..., or /var/...)`,
    );
  }
  if (nodeOs === 'macos') {
    const macHit = findForbiddenAbsPrefix(
      normalized,
      MACOS_FORBIDDEN_ABS_PREFIXES,
      true,
    );
    if (macHit !== null) {
      return loc(
        locale,
        `macOS 节点路径不能位于系统核心目录 '${macHit}' 下, 请改用 /Users/...、/Volumes/... 或 /opt/... 等数据目录`,
        `on macOS cannot be inside system directory '${macHit}'; use /Users/..., /Volumes/..., or /opt/...`,
      );
    }
  }
  return null;
};

const WINDOWS_DRIVE_ROOT_RE = /^[A-Za-z]:[\\/]*$/;
const WINDOWS_RESERVED_DEVICE_RE =
  /^(?:CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\.|$)/i;
const WINDOWS_FORBIDDEN_REL_PREFIXES: readonly string[] = [
  'Windows',
  'ProgramData',
  'System32',
  'Recovery',
  'PerfLogs',
  'Boot',
  'path/to',
];

/** 校验 Windows 节点安全盘符绝对路径 (拒绝盘符根目录、系统核心目录、保留设备名与路径穿越) */
export const validateWindowsAbsPath = (
  val: unknown,
  safeWinRe: RegExp,
  locale?: ReddLocale,
): string | null => {
  if (typeof val === 'string' && WINDOWS_DRIVE_ROOT_RE.test(val)) {
    return loc(
      locale,
      `不能使用驱动器根目录 '${val}', 请改用具体数据目录 (如 C:/Users/dev/redd-backups 或 D:/backups/redd)`,
      `cannot use drive root '${val}'; choose a data directory (e.g. C:/Users/dev/redd-backups or D:/backups/redd)`,
    );
  }
  if (
    typeof val !== 'string' ||
    !safeWinRe.test(val) ||
    hasPathTraversal(val) ||
    val.includes('CHANGE_ME')
  ) {
    return loc(
      locale,
      "Windows 节点必须使用安全的盘符绝对路径 (如 C:/Users/dev/redd-backups 或 D:\\backups\\redd, 不含 '.' / '..'、空格、引号或 Shell 元字符, 且不含 CHANGE_ME)",
      "on Windows must be a safe drive absolute path (e.g. C:/Users/dev/redd-backups or D:\\backups\\redd; no '.' / '..', spaces, quotes, shell metacharacters, or CHANGE_ME)",
    );
  }
  const restSegments = val
    .slice(2)
    .replaceAll('\\', '/')
    .replace(/^\/+/, '')
    .replace(/\/+$/, '')
    .split('/');
  if (
    restSegments.some(
      (seg) =>
        seg === '' ||
        seg === '.' ||
        seg === '..' ||
        WINDOWS_RESERVED_DEVICE_RE.test(seg),
    )
  ) {
    return loc(
      locale,
      "Windows 节点路径不能包含 '.' / '..' 或保留设备名 (CON/PRN/AUX/NUL/COM1-9/LPT1-9)",
      "on Windows cannot contain '.' / '..' or reserved device names (CON/PRN/AUX/NUL/COM1-9/LPT1-9)",
    );
  }
  const relPosix = restSegments.join('/');
  const winHit = findForbiddenAbsPrefix(
    relPosix,
    WINDOWS_FORBIDDEN_REL_PREFIXES,
    true,
  );
  if (winHit === 'path/to') {
    return loc(
      locale,
      "不能使用示例占位路径 'path/to', 请填写真实 Windows 绝对路径",
      "cannot use placeholder path 'path/to'; provide a real Windows absolute path",
    );
  }
  if (winHit !== null) {
    return loc(
      locale,
      `Windows 节点路径不能位于受保护的系统目录 '${winHit}' 下, 请改用 C:/Users/... 或数据盘目录 (如 D:/backups/redd)`,
      `on Windows cannot be inside protected system directory '${winHit}'; use C:/Users/... or a data drive (e.g. D:/backups/redd)`,
    );
  }
  return null;
};

export const findForbiddenAbsPrefix = (
  normalized: string,
  prefixes: readonly string[],
  caseInsensitive = false,
): string | null => {
  const hay = caseInsensitive ? normalized.toLowerCase() : normalized;
  for (const prefix of prefixes) {
    const needle = caseInsensitive ? prefix.toLowerCase() : prefix;
    if (hay === needle || hay.startsWith(`${needle}/`)) return prefix;
  }
  return null;
};

export const VALID_WORKLOADS = new Set([
  'cache',
  'balanced',
  'write-heavy',
  'read-heavy',
]);
export const VALID_PERSISTENCE = new Set([
  'memory-only',
  'rdb',
  'aof',
  'hybrid',
]);
export const VALID_EVICTION_POLICIES = new Set([
  'allkeys-lru',
  'allkeys-lfu',
  'volatile-lru',
  'volatile-lfu',
  'allkeys-random',
  'volatile-random',
  'volatile-ttl',
  'noeviction',
]);

export const isPlainObject = (val: unknown): val is Record<string, unknown> =>
  val !== null && typeof val === 'object' && !Array.isArray(val);

export const hasPathTraversal = (p: string): boolean =>
  p.split(/[/\\]/).includes('..');

export const checkAllowedKeys = (
  obj: Record<string, unknown>,
  allowed: Set<string>,
  scope: string,
  locale?: ReddLocale,
): void => {
  for (const key of Object.keys(obj)) {
    if (!allowed.has(key)) {
      throw new ConfigError(
        loc(
          locale,
          `${scope} 包含不支持的字段: '${key}'`,
          `${scope} contains unsupported field '${key}'`,
        ),
      );
    }
  }
};

export const isValidAlnum = (val: unknown, re: RegExp): val is string =>
  typeof val === 'string' &&
  val.length > 0 &&
  re.test(val) &&
  val !== 'CHANGE_ME';

export const checkAlnum = (
  val: unknown,
  label: string,
  re: RegExp,
  locale?: ReddLocale,
): string => {
  if (!isValidAlnum(val, re)) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为非空字母数字字符串, 且不能为 CHANGE_ME`,
        `${label} must be a non-empty alphanumeric string and not CHANGE_ME`,
      ),
    );
  }
  return val;
};

export const checkIntRange = (
  val: unknown,
  min: number,
  max: number,
  label: string,
  locale?: ReddLocale,
): number => {
  if (
    typeof val !== 'number' ||
    !Number.isSafeInteger(val) ||
    val < min ||
    val > max
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为 ${min}-${max} 之间的整数, 当前为 ${String(val)}`,
        `${label} must be an integer between ${min} and ${max} (got ${String(val)})`,
      ),
    );
  }
  return val;
};

export const checkFiniteRange = (
  val: unknown,
  min: number,
  max: number,
  label: string,
  locale?: ReddLocale,
): void => {
  if (
    typeof val !== 'number' ||
    !Number.isFinite(val) ||
    val < min ||
    val > max
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 必须为 ${min}-${max} 之间的有限数字, 当前为 ${String(val)}`,
        `${label} must be a finite number between ${min} and ${max} (got ${String(val)})`,
      ),
    );
  }
};

export const checkPattern = (
  val: unknown,
  re: RegExp,
  label: string,
  opts?: { forbidDotDot?: boolean; locale?: ReddLocale },
): string => {
  if (
    typeof val !== 'string' ||
    !re.test(val) ||
    (opts?.forbidDotDot && val.includes('..'))
  ) {
    throw new ConfigError(
      loc(
        opts?.locale,
        `${label} 格式非法或含不允许字符: '${String(val)}'`,
        `${label} has invalid format or disallowed characters: '${String(val)}'`,
      ),
    );
  }
  return val;
};

export const checkDnsLabel = (
  val: unknown,
  label: string,
  maxLen: number,
  re: RegExp,
  locale?: ReddLocale,
): string => {
  if (
    typeof val !== 'string' ||
    val.length === 0 ||
    val.length > maxLen ||
    !re.test(val)
  ) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 须为合规 DNS-1123 标签 (仅小写字母、数字和中间连字符, <= ${maxLen} 字符), 当前为 '${String(val)}'`,
        `${label} must be a valid DNS-1123 label (lowercase alphanumeric and interior '-', <= ${maxLen} chars; got '${String(val)}')`,
      ),
    );
  }
  return val;
};

export const checkK8sResourceName = (
  val: unknown,
  label: string,
  re: RegExp,
  locale?: ReddLocale,
): void => {
  if (typeof val !== 'string') {
    throw new ConfigError(
      loc(locale, `${label} 必须为字符串`, `${label} must be a string`),
    );
  }
  if (val === '') return;
  if (val.length > 253 || !re.test(val)) {
    throw new ConfigError(
      loc(
        locale,
        `${label} 须为合规 Kubernetes 资源名 (小写字母、数字、点或连字符, <= 253 字符), 当前为 '${val}'`,
        `${label} must be a valid Kubernetes resource name (lowercase alphanumeric, '.', or '-', <= 253 chars; got '${val}')`,
      ),
    );
  }
};

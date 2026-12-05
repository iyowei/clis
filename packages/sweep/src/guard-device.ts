/**
 * 设备边界探测内核 (内部模块, 供 `guard.ts` 的 `findCrossDeviceTargets` 委托实现)。
 * 职责: 为每条目标解析最具体归属根并按 `st_dev` 判别跨设备形态 (`on-path` / `target-itself`)。
 * 规则: 根用 `stat` (跟随链接取实际目录设备), 目标用 `lstat` (不跟随链接), 跨设备时再用 `stat(dirname)` 区分挂载点位置;
 * 红线: 任一探针不可核验 (返回 null) 时保守不判跨设备; 并发上限由上游注入, 结果保输入顺序去重输出。
 */
import { lstat, rename } from 'node:fs/promises';
import { homedir, userInfo } from 'node:os';
import { posix, win32 } from 'node:path';

import type { GuardCode } from './codes.ts';
import type {
  CrossDeviceEntry,
  CrossDeviceKind,
  DeviceProbe,
  PathStyle,
  RejectedTarget,
  RejectionDetails,
} from './guard.ts';
import { type SweepLocale, loc } from './locale.ts';

const WIN32_ABS_HOME_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

/** 跨平台原子重命名 (Windows 下对杀软/索引瞬时句柄锁 EPERM/EACCES/EBUSY 退避重试) */
export async function renameFileWithWinRetry(
  src: string,
  dest: string,
): Promise<void> {
  for (let attempt = 0; attempt < 4; attempt += 1) {
    try {
      await rename(src, dest);
      return;
    } catch (error) {
      const code = (error as { code?: string }).code;
      if (
        process.platform === 'win32' &&
        (code === 'EPERM' || code === 'EACCES' || code === 'EBUSY') &&
        attempt < 3
      ) {
        await new Promise((done) => setTimeout(done, 40 * (attempt + 1)));
        continue;
      }
      throw error;
    }
  }
}

/** 采集原始未折叠路径中所有曾充当过中间父目录穿越的前缀 (用于拦 `<file>/../<file>` 同名普通文件自穿越) */
function collectTraversedAncestors(
  trimmed: string,
  isWin32: boolean,
): Set<string> {
  const pathOps = isWin32 ? win32 : posix;
  const splitParts = (tail: string): string[] =>
    isWin32 ? tail.split(/[\\/]+/) : tail.split('/');
  let prefix: string;
  let rawParts: string[];
  if (pathOps.isAbsolute(trimmed)) {
    const rawRoot = pathOps.parse(trimmed).root;
    prefix = pathOps.normalize(rawRoot);
    rawParts = splitParts(trimmed.slice(rawRoot.length));
  } else {
    const cwd = pathOps.resolve('.');
    const rawRoot = pathOps.parse(cwd).root;
    prefix = pathOps.normalize(rawRoot);
    rawParts = [
      ...splitParts(cwd.slice(rawRoot.length)),
      ...splitParts(trimmed),
    ];
  }
  const parts = rawParts.filter((p) => p !== '' && p !== '.');
  const ancestors = new Set<string>();
  let cursor = prefix;
  for (let i = 0; i < parts.length; i += 1) {
    const part = parts[i]!;
    if (part === '..') {
      cursor = pathOps.dirname(cursor);
      continue;
    }
    cursor = pathOps.join(cursor, part);
    if (i < parts.length - 1) {
      ancestors.add(isWin32 ? cursor.toLowerCase() : cursor);
    }
  }
  return ancestors;
}

/** 折叠配置路径 (仅在原始未折叠软链链校验通过后调用, 严格按目标平台风味处理分隔符) */
export function normalizeSafeConfigPath(
  configPath: string,
  isWin32: boolean,
): string {
  const trimmed = configPath.trim();
  if (trimmed === '') return trimmed;
  const pathOps = isWin32 ? win32 : posix;
  return pathOps.isAbsolute(trimmed)
    ? pathOps.normalize(trimmed)
    : pathOps.resolve(trimmed);
}

/** 单源校验配置文件原始路径链: 拦截 Win32 盘符相对路径、非法目录/点段结尾、非系统符号链接、非目录祖先与非普通文件 (如 FIFO) */
export async function inspectConfigPathChain(
  configPath: string,
  chain: readonly string[],
  isWin32: boolean,
  locale?: SweepLocale,
): Promise<string | null> {
  const trimmed = configPath.trim();
  if (trimmed === '') {
    return loc(
      locale,
      '配置路径不能为空',
      'Configuration path cannot be empty',
    );
  }
  if (isWin32 && /^[A-Za-z]:(?![/\\])/.test(trimmed)) {
    return loc(
      locale,
      `拒绝经由不安全盘符相对路径读取配置 (${configPath})`,
      `Refused to load configuration via drive-relative path (${configPath})`,
    );
  }
  if (isWin32 && /^[\\/]{2,}[?.][\\/]/.test(trimmed)) {
    return loc(
      locale,
      `拒绝经由 Win32 设备命名空间路径读取配置 (${configPath})`,
      `Refused to load configuration via Win32 device namespace path (${configPath})`,
    );
  }
  if (chain.length === 0) {
    return loc(
      locale,
      `配置路径必须为普通文件 (${configPath})`,
      `Configuration path must be a regular file (${configPath})`,
    );
  }
  const trailingSep = isWin32 ? /[\\/]$/ : /\/$/;
  const dotLeaf = isWin32 ? /(?:^|[\\/])\.\.?$/ : /(?:^|\/)\.\.?$/;
  if (trailingSep.test(trimmed) || dotLeaf.test(trimmed)) {
    return loc(
      locale,
      `配置路径必须为普通文件 (${configPath})`,
      `Configuration path must be a regular file (${configPath})`,
    );
  }
  const pathOps = isWin32 ? win32 : posix;
  const rawLeaf = pathOps.isAbsolute(trimmed)
    ? pathOps.normalize(trimmed)
    : pathOps.resolve(trimmed);
  const rootLen = pathOps.parse(rawLeaf).root.length;
  const trimmedLeaf = rawLeaf.replace(isWin32 ? /[\\/]+$/ : /\/+$/, '');
  const leaf =
    trimmedLeaf.length >= rootLen && trimmedLeaf !== '' ? trimmedLeaf : rawLeaf;
  const traversedAncestors = collectTraversedAncestors(trimmed, isWin32);
  for (const segment of chain) {
    const isLeaf = isWin32
      ? segment.toLowerCase() === leaf.toLowerCase()
      : segment === leaf;
    const segKey = isWin32 ? segment.toLowerCase() : segment;
    const traversedAsDir = traversedAncestors.has(segKey);
    if (
      !isLeaf &&
      !isWin32 &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(segment)
    ) {
      continue;
    }
    try {
      const st = await lstat(segment);
      if (st.isSymbolicLink()) {
        return loc(
          locale,
          `拒绝经由符号链接读取配置 (${segment})`,
          `Refused to load configuration via symlink (${segment})`,
        );
      }
      if ((!isLeaf || traversedAsDir) && !st.isDirectory()) {
        return loc(
          locale,
          `配置路径祖先不是目录 (${segment})`,
          `Configuration path ancestor is not a directory (${segment})`,
        );
      }
      if (isLeaf && !st.isFile()) {
        return loc(
          locale,
          `配置路径必须为普通文件 (${configPath})`,
          `Configuration path must be a regular file (${configPath})`,
        );
      }
    } catch (error) {
      const code = (error as { code?: string }).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      const msg = error instanceof Error ? error.message : String(error);
      return loc(
        locale,
        `读取配置失败 (${configPath}): ${msg}`,
        `Failed to load configuration (${configPath}): ${msg}`,
      );
    }
  }
  return null;
}

/** 按 NTFS 规则剥离 Windows 路径段尾随空格与点 (保留父目录段 `..`) */
export function stripWinSegmentNoise(rawPath: string): string {
  return rawPath
    .split(/([\\/]+)/)
    .map((part) => {
      if (part === '' || /^[\\/]+$/.test(part)) return part;
      const noTrailWs = part.replace(/\s+$/, '');
      return noTrailWs === '..' ? '..' : noTrailWs.replace(/[.\s]+$/, '');
    })
    .join('');
}

/** Win32 DOS 保留设备名 (含扩展名形态如 aux.txt / nul.log) */
const WIN32_RESERVED_DEVICE_RE =
  /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i;

/** 判定是否为 Win32 内核 GLOBALROOT 设备命名空间根路径 */
export function isWinGlobalRootPath(rawPath: string): boolean {
  return /^[\\/]{2,}[?.][\\/]globalroot(?:[\\/]|$)/i.test(rawPath);
}

/** 归一 Win32 扩展前缀 (`\\?\UNC\` / `//?/UNC/` -> `\\`; `\\?\C:\` / `///?/C:/` / `\\?\C:` -> `C:\`) 以便精确识别文件系统根 */
export function normalizeWinRootPrefix(rawPath: string): string {
  const uncMatch = /^[\\/]{2,}[?.][\\/]unc[\\/](.*)$/i.exec(rawPath);
  if (uncMatch !== null) return `\\\\${uncMatch[1] ?? ''}`;
  const driveMatch = /^[\\/]{2,}[?.][\\/]([A-Za-z]:)([\\/].*)?$/i.exec(rawPath);
  if (driveMatch !== null) {
    return `${driveMatch[1]!}${driveMatch[2] || '\\'}`;
  }
  return rawPath;
}

/** 判定单个 Win32 非根路径段是否含 NTFS 尾随点/空白、备用数据流冒号、DOS 保留设备名或折叠后退化为空/`.`/`..` */
export function isWinUnsafeSegment(segment: string): boolean {
  if (/[.\s]+$/.test(segment) || segment.includes(':')) return true;
  const cleaned = stripWinSegmentNoise(segment);
  return (
    cleaned === '' ||
    cleaned === '.' ||
    cleaned === '..' ||
    WIN32_RESERVED_DEVICE_RE.test(cleaned)
  );
}

/** 判定路径是否包含 `.git` (任意大小写) 段, 防止删除 `.git` 本体或其内部子目录 */
export function hasGitPathSegment(target: string, isWin: boolean): boolean {
  return (isWin ? target.split(/[\\/]+/) : target.split('/')).some(
    (seg) =>
      seg !== '' &&
      (isWin ? stripWinSegmentNoise(seg) : seg).toLowerCase() === '.git',
  );
}

/** 判定 Win32 锚链路径是否属于不安全形态 (盘符相对路径或设备前缀) */
export function isUnsafeWinAnchorPath(p: string): boolean {
  return /^[A-Za-z]:(?![/\\])/.test(p) || /^[\\/]{2,}[?.][\\/]/.test(p);
}

/** 读取环境变量 (Win32 大小写无关匹配) */
function readEnvCaseAware(
  env: NodeJS.ProcessEnv,
  name: string,
  isWin32: boolean,
): string | undefined {
  if (!isWin32) return env[name];
  const direct = env[name];
  if (direct !== undefined) return direct;
  const upper = name.toUpperCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toUpperCase() === upper && v !== undefined) return v;
  }
  return undefined;
}

/** 零抛错且拒绝空串/相对路径的操作系统家目录解析 (显式设空或相对路径时拒不回退 passwd) */
export function safeOsHomedir(
  env: NodeJS.ProcessEnv = process.env,
  platform: NodeJS.Platform = process.platform,
): string {
  const isWin32 = platform === 'win32';
  const isAbs = (p: string): boolean =>
    isWin32 ? WIN32_ABS_HOME_RE.test(p) : p.startsWith('/');
  if (isWin32) {
    const profile = readEnvCaseAware(env, 'USERPROFILE', true);
    if (profile !== undefined) {
      const trimmed = profile.trim();
      return trimmed !== '' && isAbs(trimmed) ? trimmed : '';
    }
    const drive = readEnvCaseAware(env, 'HOMEDRIVE', true);
    const homePath = readEnvCaseAware(env, 'HOMEPATH', true);
    if (drive !== undefined || homePath !== undefined) {
      const combined = `${drive ?? ''}${homePath ?? ''}`.trim();
      return combined !== '' && isAbs(combined) ? combined : '';
    }
  } else {
    const homeEnv = readEnvCaseAware(env, 'HOME', false);
    if (homeEnv !== undefined) {
      const trimmed = homeEnv.trim();
      return trimmed !== '' && isAbs(trimmed) ? trimmed : '';
    }
  }
  try {
    const direct = homedir().trim();
    if (direct !== '' && isAbs(direct)) return direct;
  } catch {
    // ignore ERR_SYSTEM_ERROR in minimal containers
  }
  try {
    const fallback = userInfo().homedir.trim();
    if (fallback !== '' && isAbs(fallback)) return fallback;
  } catch {
    // ignore missing passwd entry
  }
  return '';
}

/** 安全闸双语文案构造 (内部复用, 保持 guard.ts 精炼) */
export function guardCancelMessage(locale?: SweepLocale): string {
  return loc(
    locale,
    '安全闸校验在逐目标检查点被取消',
    'Safety guard validation cancelled at per-target checkpoint',
  );
}

const GUARD_STATIC_ZH: Record<
  Exclude<GuardCode, 'GUARD_ROOT_ANCHOR_SYMLINK' | 'GUARD_INVALID_LEAF'>,
  string
> = {
  GUARD_LEAF_NOT_NODE_MODULES: '路径末段不是 node_modules',
  GUARD_TARGET_MISSING: 'realpath 失败 (目标不存在或不可读)',
  GUARD_TARGET_UNREADABLE: 'realpath 失败 (目标不存在或不可读)',
  GUARD_REALPATH_FAILED: 'realpath 失败 (目标不存在或不可读)',
  GUARD_FILESYSTEM_ROOT_BODY: '目标是文件系统根本体',
  GUARD_HOME_BODY: '目标是 home 本体',
  GUARD_REAL_LEAF_NOT_NODE_MODULES: 'realpath 后的末段不是 node_modules',
  GUARD_OUTSIDE_ROOTS: 'realpath 后不在任何 root 之下',
  GUARD_DUPLICATE_TARGET: '重复目标 (realpath 去重)',
};

const GUARD_STATIC_EN: Record<
  Exclude<GuardCode, 'GUARD_ROOT_ANCHOR_SYMLINK' | 'GUARD_INVALID_LEAF'>,
  string
> = {
  GUARD_LEAF_NOT_NODE_MODULES: 'target leaf name is not node_modules',
  GUARD_TARGET_MISSING: 'realpath failed (target missing or unreadable)',
  GUARD_TARGET_UNREADABLE: 'realpath failed (target missing or unreadable)',
  GUARD_REALPATH_FAILED: 'realpath failed (target missing or unreadable)',
  GUARD_FILESYSTEM_ROOT_BODY: 'target is the filesystem root',
  GUARD_HOME_BODY: 'target is the home directory itself',
  GUARD_REAL_LEAF_NOT_NODE_MODULES:
    'resolved realpath leaf name is not node_modules',
  GUARD_OUTSIDE_ROOTS: 'resolved realpath is outside all configured roots',
  GUARD_DUPLICATE_TARGET: 'duplicate target (deduplicated by realpath)',
};

export function makeGuardRejection(
  target: string,
  code: GuardCode,
  locale?: SweepLocale,
  details?: RejectionDetails,
  resolvedLeaf?: boolean,
): RejectedTarget {
  let message: string;
  if (code === 'GUARD_ROOT_ANCHOR_SYMLINK') {
    const root = details?.root ?? '';
    const link = details?.symlink ?? '';
    message = loc(
      locale,
      `根锚点被换位为符号链接 (根: ${root}; 符号链接: ${link}), 请把配置根改为不含符号链接的真实路径`,
      `root anchor became a symlink (root: ${root}; symlink: ${link}); configure a real path without symlinks`,
    );
  } else if (code === 'GUARD_INVALID_LEAF') {
    message =
      resolvedLeaf === true
        ? loc(
            locale,
            'realpath 后的末段不合法或不在本次允许清理目标范围内',
            'resolved realpath leaf name is invalid or outside allowed cleanup scope',
          )
        : loc(
            locale,
            '路径末段不合法或不在本次允许清理目标范围内',
            'target leaf name is invalid or outside allowed cleanup scope',
          );
  } else {
    message = locale === 'en' ? GUARD_STATIC_EN[code] : GUARD_STATIC_ZH[code];
  }
  return {
    target,
    code,
    message,
    ...(details !== undefined ? { details } : {}),
  };
}

/** 解析最具体归属根 (包含目标且层级最深的根, 使独立声明的挂载点根成为参照面); 无归属返回 null */
function owningRoot(
  target: string,
  roots: string[],
  style: PathStyle,
  insideAnyRoot: (
    realPath: string,
    roots: string[],
    style: PathStyle,
  ) => boolean,
): string | null {
  let best: string | null = null;
  for (const root of roots) {
    if (!insideAnyRoot(target, [root], style)) continue;
    if (best === null || insideAnyRoot(root, [best], style)) best = root;
  }
  return best;
}

export async function runCrossDeviceProbe(params: {
  targets: string[];
  roots: string[];
  style: PathStyle;
  probe: DeviceProbe;
  concurrency: number;
  insideAnyRoot: (
    realPath: string,
    roots: string[],
    style: PathStyle,
  ) => boolean;
}): Promise<CrossDeviceEntry[]> {
  const { targets, roots, style, probe, concurrency, insideAnyRoot } = params;
  if (targets.length === 0 || roots.length === 0) return [];

  const owners: (string | null)[] = Array.from({ length: targets.length });
  const uniqueRoots: string[] = [];
  const rootSeen = new Set<string>();
  for (let i = 0; i < targets.length; i += 1) {
    const owner = owningRoot(targets[i]!, roots, style, insideAnyRoot);
    owners[i] = owner;
    if (owner !== null && !rootSeen.has(owner)) {
      rootSeen.add(owner);
      uniqueRoots.push(owner);
    }
  }

  const devices = new Map<string, number | null>();
  await Promise.all(
    uniqueRoots.map(async (root) => {
      devices.set(root, await probe(root, true));
    }),
  );

  const probedKinds: (CrossDeviceKind | null)[] = Array.from({
    length: targets.length,
  });
  let next = 0;
  const workerCount = Math.min(concurrency, targets.length);
  await Promise.all(
    Array.from({ length: workerCount }, async () => {
      while (next < targets.length) {
        const index = next;
        next += 1;
        const target = targets[index]!;
        const root = owners[index];
        if (root === null || root === undefined) {
          probedKinds[index] = null;
          continue;
        }
        const rootDev = devices.get(root);
        if (rootDev === null || rootDev === undefined) {
          probedKinds[index] = null;
          continue;
        }
        const targetDev = await probe(target, false);
        if (targetDev === null || targetDev === rootDev) {
          probedKinds[index] = null;
          continue;
        }
        const parentDev = await probe(style.ops.dirname(target), true);
        probedKinds[index] =
          parentDev !== null && parentDev !== targetDev
            ? 'target-itself'
            : 'on-path';
      }
    }),
  );

  const found = new Map<string, CrossDeviceKind>();
  for (let i = 0; i < targets.length; i += 1) {
    const kind = probedKinds[i];
    if (kind !== null && kind !== undefined) found.set(targets[i]!, kind);
  }
  return [...found.entries()].map(([target, kind]) => ({ target, kind }));
}

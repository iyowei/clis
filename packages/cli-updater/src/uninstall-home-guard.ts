/**
 * 卸载阶段动态 `$HOME` / `%USERPROFILE%` 安全解析器:
 * - 在 `.trim()` 之前即拦截空串、首尾空白、C0 控制符、相对路径、双斜杠或含 `.` / `..` 段的非法家目录 (fail-closed);
 * - 显式检查目标平台路径风味及 Windows 重复大小写环境变量键;
 * - 独立采集 OS `userInfo().homedir` 与 `homedir()` 作为纵深比对集合, 防诱饵 `HOME` 遮蔽真实 `/etc/passwd` 家目录。
 */
import { homedir as osHomedir, userInfo } from 'node:os';

import { isAbsoluteAnyFlavor } from './standalone-safety.ts';

export interface UninstallHomeGuard {
  /** 参与重合/祖先/直属子项防御比对的有效家目录列表 */
  homeDirs: string[];
  /** 是否检测到显式传入或环境变量设置但非法的家目录 (命中时卸载与删配置一律 fail-closed 拒绝) */
  invalidExplicitHome: boolean;
}

function hasControlChar(raw: string): boolean {
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function findAllEnvEntries(
  env: Record<string, string | undefined>,
  key: string,
  caseInsensitive: boolean,
): string[] {
  const out: string[] = [];
  if (!caseInsensitive) {
    if (
      Object.prototype.hasOwnProperty.call(env, key) &&
      env[key] !== undefined
    ) {
      out.push(env[key]);
    }
    return out;
  }
  const lower = key.toLowerCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toLowerCase() === lower && v !== undefined) {
      out.push(v);
    }
  }
  return out;
}

function isValidTargetHome(raw: string, platform: NodeJS.Platform): boolean {
  if (raw === '' || raw !== raw.trim() || hasControlChar(raw)) return false;
  if (!isAbsoluteAnyFlavor(raw)) return false;
  return platform === 'win32'
    ? /^[A-Za-z]:[/\\]/.test(raw)
    : raw.startsWith('/');
}

function safePasswdHome(): string {
  try {
    return userInfo().homedir;
  } catch {
    return '';
  }
}

function safeOsHome(): string {
  try {
    return osHomedir();
  } catch {
    return '';
  }
}

function appendUniqueValid(
  list: string[],
  raw: string,
  platform: NodeJS.Platform,
): void {
  if (raw !== '' && isValidTargetHome(raw, platform) && !list.includes(raw)) {
    list.push(raw);
  }
}

/** 解析卸载阶段用于防误删 `$HOME` 的受保护家目录列表与非法环境标记 */
export function resolveUninstallHomeGuard(options: {
  homeDir?: string;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
}): UninstallHomeGuard {
  const platform = options.platform ?? process.platform;
  const homeDirs: string[] = [];
  let invalidExplicitHome = false;

  if (options.homeDir !== undefined) {
    if (!isValidTargetHome(options.homeDir, platform)) {
      return { homeDirs: [], invalidExplicitHome: true };
    }
    homeDirs.push(options.homeDir);
    if (platform === process.platform) {
      appendUniqueValid(homeDirs, safePasswdHome(), platform);
    }
    return { homeDirs, invalidExplicitHome: false };
  }

  const env = options.env ?? (platform === process.platform ? process.env : {});

  if (platform === 'win32') {
    const profiles = findAllEnvEntries(env, 'USERPROFILE', true);
    const drives = findAllEnvEntries(env, 'HOMEDRIVE', true);
    const hpaths = findAllEnvEntries(env, 'HOMEPATH', true);
    if (profiles.length > 0) {
      for (const val of profiles) {
        if (isValidTargetHome(val, 'win32')) {
          appendUniqueValid(homeDirs, val, 'win32');
        } else {
          invalidExplicitHome = true;
        }
      }
      if (drives.length > 0 && hpaths.length > 0) {
        appendUniqueValid(homeDirs, `${drives[0]!}${hpaths[0]!}`, 'win32');
      }
    } else if (drives.length > 0 || hpaths.length > 0) {
      if (drives.length !== 1 || hpaths.length !== 1) {
        invalidExplicitHome = true;
      } else {
        const combined = `${drives[0]!}${hpaths[0]!}`;
        if (isValidTargetHome(combined, 'win32')) {
          appendUniqueValid(homeDirs, combined, 'win32');
        } else {
          invalidExplicitHome = true;
        }
      }
    }
  } else {
    const homes = findAllEnvEntries(env, 'HOME', false);
    for (const val of homes) {
      if (isValidTargetHome(val, platform)) {
        appendUniqueValid(homeDirs, val, platform);
      } else {
        invalidExplicitHome = true;
      }
    }
  }

  // 独立采集 OS passwd (userInfo) 与 os.homedir(), 防止诱饵 HOME 在 Node 下遮蔽真实 /etc/passwd 家目录
  if (platform === process.platform) {
    appendUniqueValid(homeDirs, safePasswdHome(), platform);
    appendUniqueValid(homeDirs, safeOsHome(), platform);
  }

  return { homeDirs, invalidExplicitHome };
}

/** 判定目录内是否仍有除保留/自身项外的非点工具目录 (列举失败时 fail-closed 返回 true) */
export function hasRemainingAppsInDir(
  entries: readonly string[] | null,
  ignored: ReadonlySet<string>,
  isWin: boolean,
): boolean {
  if (entries === null) return true;
  for (const entry of entries) {
    if (entry.startsWith('.')) continue;
    const key = isWin ? entry.toLowerCase() : entry;
    if (!ignored.has(key)) return true;
  }
  return false;
}

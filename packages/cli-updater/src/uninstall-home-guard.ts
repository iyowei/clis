/**
 * 卸载阶段动态 `$HOME` / `%USERPROFILE%` 安全解析器:
 * - 拦截显式传入或环境变量中设置的空串、相对路径、控制符或含 `.` / `..` 段的非法家目录 (fail-closed, 杜绝 `HOME=""` 绕过防线);
 * - 在未显式设环境变量时回退 OS `homedir()` / `userInfo().homedir`, 防止 `env -u HOME` 放空动态 `$HOME` 防护。
 */
import { resolveSafeHomeDir } from '@iyowei/cli-i18n';

import { isAbsoluteAnyFlavor } from './standalone-safety.ts';

export interface UninstallHomeGuard {
  /** 参与重合/祖先/直属子项防御比对的有效家目录列表 */
  homeDirs: string[];
  /** 是否检测到显式传入或环境变量设置但非法的家目录 (命中时卸载与删配置一律 fail-closed 拒绝) */
  invalidExplicitHome: boolean;
}

function findEnvEntry(
  env: Record<string, string | undefined>,
  key: string,
  caseInsensitive: boolean,
): { present: boolean; value: string } {
  if (
    Object.prototype.hasOwnProperty.call(env, key) &&
    env[key] !== undefined
  ) {
    return { present: true, value: env[key] };
  }
  if (!caseInsensitive) return { present: false, value: '' };
  const lower = key.toLowerCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toLowerCase() === lower && v !== undefined) {
      return { present: true, value: v };
    }
  }
  return { present: false, value: '' };
}

function isValidTargetHome(raw: string, platform: NodeJS.Platform): boolean {
  const trimmed = raw.trim();
  if (trimmed === '' || !isAbsoluteAnyFlavor(trimmed)) return false;
  return platform === 'win32'
    ? /^[A-Za-z]:[/\\]/.test(trimmed)
    : trimmed.startsWith('/');
}

/** 解析卸载阶段用于防误删 `$HOME` 的受保护家目录列表与非法环境标记 */
export function resolveUninstallHomeGuard(options: {
  homeDir?: string;
  env?: Record<string, string | undefined>;
  platform?: NodeJS.Platform;
}): UninstallHomeGuard {
  const platform = options.platform ?? process.platform;
  if (options.homeDir !== undefined) {
    const trimmed = options.homeDir.trim();
    if (trimmed === '' || !isAbsoluteAnyFlavor(trimmed)) {
      return { homeDirs: [], invalidExplicitHome: true };
    }
    return { homeDirs: [trimmed], invalidExplicitHome: false };
  }

  const env = options.env ?? (platform === process.platform ? process.env : {});
  const homeDirs: string[] = [];
  let invalidExplicitHome = false;

  if (platform === 'win32') {
    const profile = findEnvEntry(env, 'USERPROFILE', true);
    if (profile.present) {
      if (isValidTargetHome(profile.value, 'win32')) {
        homeDirs.push(profile.value.trim());
      } else {
        invalidExplicitHome = true;
      }
    } else {
      const drive = findEnvEntry(env, 'HOMEDRIVE', true);
      const hpath = findEnvEntry(env, 'HOMEPATH', true);
      if (drive.present || hpath.present) {
        const combined = `${drive.value.trim()}${hpath.value.trim()}`;
        if (isValidTargetHome(combined, 'win32')) {
          homeDirs.push(combined);
        } else {
          invalidExplicitHome = true;
        }
      }
    }
  } else {
    const homeEnv = findEnvEntry(env, 'HOME', false);
    if (homeEnv.present) {
      if (isValidTargetHome(homeEnv.value, platform)) {
        homeDirs.push(homeEnv.value.trim());
      } else {
        invalidExplicitHome = true;
      }
    }
  }

  // 即使环境变量未设或非法, 仍以 OS passwd / GetFolderPath 回退作为纵深比对集合
  const osFallback = resolveSafeHomeDir({ env: {}, platform });
  if (
    osFallback !== '' &&
    isValidTargetHome(osFallback, platform) &&
    !homeDirs.includes(osFallback)
  ) {
    homeDirs.push(osFallback);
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

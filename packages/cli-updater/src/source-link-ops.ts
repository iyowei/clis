/**
 * 本地源码软链文件系统操作原语、预/后置拆批卸载与失败回滚。
 */
import {
  existsSync,
  lstatSync,
  readlinkSync,
  rmdirSync,
  symlinkSync,
  unlinkSync,
} from 'node:fs';
import { posix, win32 } from 'node:path';

import { resolveSafeHomeDir } from '@iyowei/cli-i18n';

import {
  type PackageManager,
  isWithinDir,
  joinForPath,
  safeRealpath,
} from './detect.ts';

/** 探测到的源码开发态外部软链描述 */
export interface SourceDevLink {
  path: string;
  /** `bin`: PATH / 入口软链 (如 ~/.local/bin/fan); `package-dir`: 全局 node_modules 包软链 (如 bun/npm link) */
  kind: 'bin' | 'package-dir';
  /** 若该软链位于某包管理器的全局安装空间内, 推断出对应管理器 */
  inferredPm?: PackageManager;
}

/** 可注入的软链文件系统操作原语 */
export interface SourceLinkOps {
  isSymlink: (path: string) => boolean;
  readlink: (path: string) => string | null;
  realpath: (path: string) => string;
  unlink: (path: string) => void;
  symlink: (target: string, path: string, kind?: 'bin' | 'package-dir') => void;
  pathExists: (path: string) => boolean;
}

export interface SourceLinkDeps {
  pathExists?: (path: string) => boolean;
  isSymlink?: (path: string) => boolean;
  readlink?: (path: string) => string | null;
  realpath?: (path: string) => string;
  unlink?: (path: string) => void;
  symlink?: (
    target: string,
    path: string,
    kind?: 'bin' | 'package-dir',
  ) => void;
}

export interface RemovedDevLink {
  link: SourceDevLink;
  target: string;
}

function defaultIsSymlink(path: string): boolean {
  try {
    return lstatSync(path).isSymbolicLink();
  } catch {
    return false;
  }
}

function defaultReadlink(path: string): string | null {
  try {
    return readlinkSync(path);
  } catch {
    return null;
  }
}

function defaultUnlink(path: string, platform: NodeJS.Platform): void {
  if (!defaultIsSymlink(path)) {
    throw new Error(`Refused to unlink non-symlink path: ${path}`);
  }
  if (platform !== 'win32') {
    unlinkSync(path);
    return;
  }
  try {
    unlinkSync(path);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if ((code === 'EPERM' || code === 'EISDIR') && defaultIsSymlink(path)) {
      rmdirSync(path);
      return;
    }
    throw err;
  }
}

function defaultSymlink(
  target: string,
  path: string,
  platform: NodeJS.Platform,
  kind?: 'bin' | 'package-dir',
): void {
  if (platform === 'win32' && kind === 'package-dir') {
    // Windows NTFS Junction 必须传入绝对目标路径 (否则会按 CWD 解析)
    symlinkSync(resolveLinkTarget(path, target, 'win32'), path, 'junction');
    return;
  }
  symlinkSync(target, path);
}

export function resolveLinkTarget(
  linkPath: string,
  rawTarget: string,
  platform: NodeJS.Platform,
): string {
  const pathImpl = platform === 'win32' ? win32 : posix;
  return pathImpl.isAbsolute(rawTarget)
    ? pathImpl.normalize(rawTarget)
    : pathImpl.resolve(pathImpl.dirname(linkPath), rawTarget);
}

function resolveMultiHopRealpath(
  targetPath: string,
  isSymlink: (path: string) => boolean,
  readlink: (path: string) => string | null,
  platform: NodeJS.Platform,
): string {
  let curr = targetPath;
  const seen = new Set<string>();
  for (let hop = 0; hop < 16; hop += 1) {
    if (seen.has(curr) || !isSymlink(curr)) break;
    seen.add(curr);
    const rawTarget = readlink(curr);
    if (rawTarget === null) break;
    curr = resolveLinkTarget(curr, rawTarget, platform);
  }
  return curr;
}

/** 读取大小写容错的环境变量字符串 (去除首尾空白; win32 忽略键名大小写) */
export function readEnv(
  env: NodeJS.ProcessEnv,
  platform: NodeJS.Platform,
  ...names: string[]
): string {
  for (const name of names) {
    const val = env[name];
    if (typeof val === 'string' && val.trim() !== '') return val.trim();
  }
  if (platform === 'win32') {
    const targets = new Set(names.map((n) => n.toLowerCase()));
    for (const [k, v] of Object.entries(env)) {
      if (
        targets.has(k.toLowerCase()) &&
        typeof v === 'string' &&
        v.trim() !== ''
      ) {
        return v.trim();
      }
    }
  }
  return '';
}

const WIN32_ABS_HOME_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;

function hasEnvEntry(
  env: NodeJS.ProcessEnv,
  platform: NodeJS.Platform,
  key: string,
): boolean {
  if (env[key] !== undefined) return true;
  if (platform !== 'win32') return false;
  const lower = key.toLowerCase();
  return Object.entries(env).some(
    ([k, v]) => k.toLowerCase() === lower && v !== undefined,
  );
}

function isAbsHomeForPlatform(p: string, platform: NodeJS.Platform): boolean {
  return platform === 'win32' ? WIN32_ABS_HOME_RE.test(p) : p.startsWith('/');
}

/** 严守环境隔离: 显式传 homeDir 或 env 时校验绝对路径且拒绝穿透, 仅默认 process.env 未设 HOME 时安全回退 */
export function resolveEnvHomeDir(
  env: NodeJS.ProcessEnv,
  platform: NodeJS.Platform,
  explicitHomeDir?: string,
): string {
  if (explicitHomeDir !== undefined) {
    const trimmed = explicitHomeDir.trim();
    return trimmed !== '' && isAbsHomeForPlatform(trimmed, platform)
      ? trimmed
      : '';
  }
  if (platform === 'win32') {
    if (hasEnvEntry(env, platform, 'USERPROFILE')) {
      const userProf = readEnv(env, platform, 'USERPROFILE');
      return userProf !== '' && WIN32_ABS_HOME_RE.test(userProf)
        ? userProf
        : '';
    }
    if (
      hasEnvEntry(env, platform, 'HOMEDRIVE') ||
      hasEnvEntry(env, platform, 'HOMEPATH')
    ) {
      const drive = readEnv(env, platform, 'HOMEDRIVE');
      const homePath = readEnv(env, platform, 'HOMEPATH');
      if (drive !== '' && homePath !== '') {
        const combined = `${drive}${homePath}`;
        if (WIN32_ABS_HOME_RE.test(combined)) return combined;
      }
      return '';
    }
  } else if (hasEnvEntry(env, platform, 'HOME')) {
    const envHome = readEnv(env, platform, 'HOME');
    return envHome !== '' && envHome.startsWith('/') ? envHome : '';
  }
  return env === process.env ? resolveSafeHomeDir({ env, platform }) : '';
}

/** 返回指定 PM 常见全局 bin 目录 (用于选型优先级与预卸载归类) */
export function resolvePmGlobalBinDirs(
  pm: PackageManager,
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
  homeDir: string,
): string[] {
  const dirs: string[] = [];
  if (pm === 'bun') {
    const bunInstall = readEnv(env, platform, 'BUN_INSTALL');
    if (bunInstall !== '') dirs.push(joinForPath(bunInstall, 'bin'));
    if (homeDir !== '') dirs.push(joinForPath(homeDir, '.bun', 'bin'));
    return dirs;
  }
  if (pm === 'npm') {
    const prefix = readEnv(
      env,
      platform,
      'NPM_CONFIG_PREFIX',
      'npm_config_prefix',
    );
    if (prefix !== '') {
      dirs.push(platform === 'win32' ? prefix : joinForPath(prefix, 'bin'));
    }
    if (platform === 'win32') {
      const appData = readEnv(env, platform, 'APPDATA', 'AppData');
      if (appData !== '') dirs.push(joinForPath(appData, 'npm'));
    }
    return dirs;
  }
  if (pm === 'pnpm') {
    const pnpmHome = readEnv(env, platform, 'PNPM_HOME');
    if (pnpmHome !== '') dirs.push(pnpmHome);
    if (homeDir !== '') {
      if (platform === 'darwin')
        dirs.push(joinForPath(homeDir, 'Library', 'pnpm'));
      else if (platform !== 'win32') {
        dirs.push(joinForPath(homeDir, '.local', 'share', 'pnpm'));
      }
    }
    if (platform === 'win32') {
      const localApp = readEnv(env, platform, 'LOCALAPPDATA', 'LocalAppData');
      if (localApp !== '') dirs.push(joinForPath(localApp, 'pnpm'));
    }
    return dirs;
  }
  if (pm === 'volta') {
    const volta = readEnv(env, platform, 'VOLTA_HOME');
    if (volta !== '') dirs.push(joinForPath(volta, 'bin'));
    if (homeDir !== '') dirs.push(joinForPath(homeDir, '.volta', 'bin'));
    return dirs;
  }
  if (homeDir !== '') dirs.push(joinForPath(homeDir, '.yarn', 'bin'));
  return dirs;
}

/** 构造带默认真实 FS 回退的软链操作集 (纯 mock `isSymlink + readlink` 测试下也能自动推导多跳 `realpath`) */
export function createSourceLinkOps(
  platform: NodeJS.Platform,
  deps?: SourceLinkDeps,
): SourceLinkOps {
  const isSymlink = deps?.isSymlink ?? defaultIsSymlink;
  const readlink = deps?.readlink ?? defaultReadlink;
  const realpath =
    deps?.realpath ??
    ((targetPath: string): string => {
      const resolved = safeRealpath(targetPath);
      if (resolved !== targetPath) return resolved;
      return resolveMultiHopRealpath(targetPath, isSymlink, readlink, platform);
    });
  return {
    isSymlink,
    readlink,
    realpath,
    unlink: deps?.unlink ?? ((p) => defaultUnlink(p, platform)),
    symlink: deps?.symlink ?? ((t, p, k) => defaultSymlink(t, p, platform, k)),
    pathExists: deps?.pathExists ?? existsSync,
  };
}

function isUnsafeRootOrEmpty(linkPath: string): boolean {
  const trimmed = linkPath.trim();
  return (
    trimmed === '' ||
    trimmed === '/' ||
    trimmed === '\\' ||
    /^[A-Za-z]:[/\\]?$/.test(trimmed)
  );
}

/** 卸载前原子门卫复核: 非根目录/空路径 + 仍是符号链接 + 目标仍落在源码包根内 (防 TOCTOU 误删新装全局二进制) */
function isSafeSourceSymlinkToUnlink(
  linkPath: string,
  ops: SourceLinkOps,
  shouldUnlink?: (path: string) => boolean,
): boolean {
  if (isUnsafeRootOrEmpty(linkPath)) return false;
  if (!ops.isSymlink(linkPath)) return false;
  if (shouldUnlink !== undefined && !shouldUnlink(linkPath)) return false;
  return true;
}

/** 按安装前后时机拆分开发软链: PM 全局空间及目标 PM bin 目录内的先拆 (防与安装器冲突), 其余外部软链装成功后再拆 */
export function partitionSourceDevLinks(
  links: readonly SourceDevLink[],
  targetPmBinDirs: readonly string[] = [],
): {
  preInstall: SourceDevLink[];
  postInstall: SourceDevLink[];
} {
  const preInstall: SourceDevLink[] = [];
  const postInstall: SourceDevLink[] = [];
  for (const link of links) {
    const inTargetPmBin = targetPmBinDirs.some((dir) =>
      isWithinDir(link.path, dir),
    );
    if (
      link.kind === 'package-dir' ||
      link.inferredPm !== undefined ||
      inTargetPmBin
    ) {
      preInstall.push(link);
    } else {
      postInstall.push(link);
    }
  }
  return { preInstall, postInstall };
}

/** 原子性卸载一组软链并记录原始指向以便失败回滚 */
export function unlinkSourceDevLinks(
  links: readonly SourceDevLink[],
  ops: SourceLinkOps,
  shouldUnlink?: (path: string) => boolean,
):
  | { ok: true; removed: RemovedDevLink[] }
  | { ok: false; failedPath: string; error: Error } {
  const removed: RemovedDevLink[] = [];
  for (const link of links) {
    if (!isSafeSourceSymlinkToUnlink(link.path, ops, shouldUnlink)) continue;
    const target = ops.readlink(link.path);
    if (target === null) continue;
    try {
      ops.unlink(link.path);
      removed.push({ link, target });
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code === 'ENOENT') continue;
      rollbackRemovedDevLinks(removed, ops);
      return {
        ok: false,
        failedPath: link.path,
        error: err instanceof Error ? err : new Error(String(err)),
      };
    }
  }
  return { ok: true, removed };
}

/** 升级失败时尽力还原被预卸载的软链, 并返回未能还原的条目清单供显式告警 */
export function rollbackRemovedDevLinks(
  removed: readonly RemovedDevLink[],
  ops: SourceLinkOps,
): Array<{ path: string; reason: string }> {
  const failures: Array<{ path: string; reason: string }> = [];
  for (let i = removed.length - 1; i >= 0; i -= 1) {
    const entry = removed[i];
    if (entry === undefined) continue;
    try {
      if (ops.isSymlink(entry.link.path) || ops.pathExists(entry.link.path)) {
        failures.push({
          path: entry.link.path,
          reason: 'target path already occupied',
        });
        continue;
      }
      ops.symlink(entry.target, entry.link.path, entry.link.kind);
    } catch (err) {
      failures.push({
        path: entry.link.path,
        reason: err instanceof Error ? err.message : String(err),
      });
    }
  }
  return failures;
}

/** 在主全局安装成功后安全清理外部开发态 bin 软链: 卸载前再次复核是否仍为指向源码树的软链 */
export function cleanupPostInstallDevLinks(
  links: readonly SourceDevLink[],
  ops: SourceLinkOps,
  shouldUnlink?: (path: string) => boolean,
): {
  unlinked: string[];
  failed: Array<{ path: string; reason: string }>;
} {
  const unlinked: string[] = [];
  const failed: Array<{ path: string; reason: string }> = [];
  for (const link of links) {
    if (!isSafeSourceSymlinkToUnlink(link.path, ops, shouldUnlink)) continue;
    try {
      ops.unlink(link.path);
      unlinked.push(link.path);
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code === 'ENOENT') continue;
      failed.push({
        path: link.path,
        reason: err instanceof Error ? err.message : String(err),
      });
    }
  }
  return { unlinked, failed };
}

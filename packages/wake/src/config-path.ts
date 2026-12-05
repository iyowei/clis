/**
 * `@iyowei/wake` 配置路径解析与未折叠原始路径祖先链符号链接守卫 (防止 `HOME=""` 退化与 `symlink/..` 逃逸)。
 */
import { lstatSync } from 'node:fs';
import { homedir as osHomedir, userInfo } from 'node:os';
import { posix, resolve, win32 } from 'node:path';

import { WakeError } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import type { WakePathContext } from './types.ts';

const WIN32_ABS_PATH_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

function safeOsHomeDir(): string {
  const isAbs = (p: string): boolean =>
    p.startsWith('/') || WIN32_ABS_PATH_RE.test(p);
  try {
    const fromOs = osHomedir().trim();
    if (fromOs !== '' && isAbs(fromOs)) return fromOs;
  } catch {
    // ignore ERR_SYSTEM_ERROR in minimal containers
  }
  try {
    const fromPasswd = userInfo().homedir.trim();
    if (fromPasswd !== '' && isAbs(fromPasswd)) return fromPasswd;
  } catch {
    // ignore missing passwd entry
  }
  return '';
}

function readWin32Env(
  env: Record<string, string | undefined>,
  key: string,
): string {
  const direct = env[key];
  if (direct !== undefined) return direct.trim();
  const lower = key.toLowerCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toLowerCase() === lower && v !== undefined) return v.trim();
  }
  return '';
}

function resolveWin32EnvHome(env: Record<string, string | undefined>): string {
  if (hasWin32Env(env, 'USERPROFILE')) {
    const profile = readWin32Env(env, 'USERPROFILE');
    return profile !== '' && WIN32_ABS_PATH_RE.test(profile) ? profile : '';
  }
  const drive = readWin32Env(env, 'HOMEDRIVE');
  const homePath = readWin32Env(env, 'HOMEPATH');
  if (drive !== '' && homePath !== '') {
    const combined = `${drive}${homePath}`;
    if (WIN32_ABS_PATH_RE.test(combined)) return combined;
  }
  return '';
}

function hasWin32Env(
  env: Record<string, string | undefined>,
  key: string,
): boolean {
  if (env[key] !== undefined) return true;
  const lower = key.toLowerCase();
  return Object.entries(env).some(
    ([k, v]) => k.toLowerCase() === lower && v !== undefined,
  );
}

function joinRawPosix(base: string, ...parts: string[]): string {
  const clean = base.replace(/\/+$/, '') || '/';
  return clean === '/' ? `/${parts.join('/')}` : `${clean}/${parts.join('/')}`;
}

function joinRawWin32(base: string, ...parts: string[]): string {
  const clean = base.replace(/[/\\]+$/, '');
  return `${clean}\\${parts.join('\\')}`;
}

/** 解析默认配置文件路径 (保留原始未折叠段防 `symlink/..` 提前被词法消去) */
export function resolveDefaultWakeConfigPath(
  context: WakePathContext = {},
): string {
  const platform = context.platform ?? process.platform;
  const env = context.env ?? process.env;
  const explicitHome = context.homedir?.trim() ?? '';

  const isAbsAny = (p: string): boolean =>
    p.startsWith('/') || WIN32_ABS_PATH_RE.test(p);

  if (platform === 'win32') {
    const appData = readWin32Env(env, 'APPDATA');
    if (appData !== '' && WIN32_ABS_PATH_RE.test(appData)) {
      return joinRawWin32(appData, 'wake', 'config.json');
    }
    const hasWinHomeEnv =
      hasWin32Env(env, 'USERPROFILE') ||
      hasWin32Env(env, 'HOMEDRIVE') ||
      hasWin32Env(env, 'HOMEPATH');
    let base = '';
    if (context.homedir !== undefined && explicitHome === '') {
      base = '';
    } else if (hasWinHomeEnv) {
      base = resolveWin32EnvHome(env);
    } else if (context.homedir !== undefined) {
      base = explicitHome !== '' && isAbsAny(explicitHome) ? explicitHome : '';
    } else {
      const osHome = safeOsHomeDir();
      if (WIN32_ABS_PATH_RE.test(osHome)) base = osHome;
    }
    if (base === '') return '';
    return joinRawWin32(base, 'AppData', 'Roaming', 'wake', 'config.json');
  }

  const xdg = env.XDG_CONFIG_HOME?.trim() ?? '';
  if (xdg !== '' && xdg.startsWith('/')) {
    return joinRawPosix(xdg, 'wake', 'config.json');
  }
  let home = '';
  if (context.homedir !== undefined) {
    home = explicitHome !== '' && isAbsAny(explicitHome) ? explicitHome : '';
  } else if (env.HOME !== undefined) {
    const envHome = env.HOME.trim();
    home = envHome !== '' && envHome.startsWith('/') ? envHome : '';
  } else {
    const osHome = safeOsHomeDir();
    if (osHome.startsWith('/')) home = osHome;
  }
  if (home === '') return '';
  return joinRawPosix(home, '.config', 'wake', 'config.json');
}

/** 解析最终生效配置路径: 显式参数 `--config` > `WAKE_CONFIG` > 平台默认路径 */
export function resolveWakeConfigPath(context: WakePathContext = {}): string {
  const explicit = context.configPath?.trim();
  if (explicit) return explicit;
  const envPath = (context.env ?? process.env).WAKE_CONFIG?.trim();
  return envPath || resolveDefaultWakeConfigPath(context);
}

/** 逐段收集原始路径链 (保留 `..` 之前的每一级组件, 防 `symlink/..` 被词法消去绕过 lstat) */
export function collectRawPathChain(
  rawPath: string,
  platform: NodeJS.Platform = process.platform,
): string[] {
  const isWin = platform === 'win32';
  const ops = isWin ? win32 : posix;
  const splitParts = (tail: string): string[] =>
    isWin ? tail.split(/[\\/]+/) : tail.split('/');

  let prefix: string;
  let segments: string[];
  if (ops.isAbsolute(rawPath)) {
    const rawRoot = ops.parse(rawPath).root;
    prefix = ops.normalize(rawRoot);
    segments = splitParts(rawPath.slice(rawRoot.length));
  } else {
    const cwd = resolve('.');
    const rawRoot = ops.parse(cwd).root;
    prefix = ops.normalize(rawRoot);
    segments = [
      ...splitParts(cwd.slice(rawRoot.length)),
      ...splitParts(rawPath),
    ];
  }

  const chain: string[] = [];
  const seen = new Set<string>();
  let cursor = prefix;
  for (const part of segments) {
    if (part === '' || part === '.') continue;
    if (part === '..') {
      cursor = ops.dirname(cursor);
      continue;
    }
    cursor = ops.join(cursor, part);
    const key = isWin ? cursor.toLowerCase() : cursor;
    if (!seen.has(key)) {
      seen.add(key);
      chain.push(cursor);
    }
  }
  return chain;
}

function checkSingleDirSafe(
  current: string,
  errorCode: 'CONFIG_READ_FAILED' | 'CONFIG_WRITE_FAILED',
  locale?: WakeLocale,
): void {
  try {
    const st = lstatSync(current);
    if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new WakeError(
        errorCode,
        errorCode === 'CONFIG_READ_FAILED'
          ? loc(
              locale,
              `拒绝经由符号链接或非目录路径读取配置: ${current}`,
              `Refused to load configuration via symlink or non-directory path: ${current}`,
            )
          : loc(
              locale,
              `拒绝经由符号链接或非目录路径写入配置: ${current}`,
              `Refused to write configuration via symlink or non-directory path: ${current}`,
            ),
      );
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (error instanceof WakeError) throw error;
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `检查配置目录权限失败 (${current}): ${(error as Error).message}`,
        `Failed to inspect configuration directory (${current}): ${(error as Error).message}`,
      ),
      { cause: error },
    );
  }
}

const WIN32_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;

/** 按原始拼写逐段检查配置父目录及其全部祖先 (绝不词法消去 `symlink/..`) */
export function checkWakeAncestorsSafe(
  dirPath: string,
  platform: NodeJS.Platform,
  errorCode: 'CONFIG_READ_FAILED' | 'CONFIG_WRITE_FAILED',
  locale?: WakeLocale,
): void {
  if (platform === 'win32' && WIN32_DRIVE_REL_RE.test(dirPath)) {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `拒绝经由不安全盘符相对路径访问配置: ${dirPath}`,
        `Refused to access configuration via drive-relative path: ${dirPath}`,
      ),
    );
  }
  if (platform === 'win32' && WIN32_DEVICE_PREFIX_RE.test(dirPath)) {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `拒绝经由 Win32 设备命名空间路径访问配置: ${dirPath}`,
        `Refused to access configuration via Win32 device namespace path: ${dirPath}`,
      ),
    );
  }
  for (const segment of collectRawPathChain(dirPath, platform)) {
    if (platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(segment)) {
      continue;
    }
    checkSingleDirSafe(segment, errorCode, locale);
  }
}

/** 校验配置文件父目录链 (供读/写共用; 显式抽取 `dirname` 保留 `..` 供逐段审查) */
export function checkWakeFileAncestorsSafe(
  filePath: string,
  platform: NodeJS.Platform,
  errorCode: 'CONFIG_READ_FAILED' | 'CONFIG_WRITE_FAILED',
  locale?: WakeLocale,
): void {
  if (platform === 'win32' && WIN32_DRIVE_REL_RE.test(filePath)) {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `拒绝经由不安全盘符相对路径访问配置: ${filePath}`,
        `Refused to access configuration via drive-relative path: ${filePath}`,
      ),
    );
  }
  if (platform === 'win32' && WIN32_DEVICE_PREFIX_RE.test(filePath)) {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `拒绝经由 Win32 设备命名空间路径访问配置: ${filePath}`,
        `Refused to access configuration via Win32 device namespace path: ${filePath}`,
      ),
    );
  }
  const ops = platform === 'win32' ? win32 : posix;
  const parent = ops.dirname(filePath);
  checkWakeAncestorsSafe(parent, platform, errorCode, locale);
}

/** 校验未折叠祖先链无符号链接并归一化目标文件路径 (防 POSIX 下 `nonexistent/../victim` 绕过软链/覆盖检查并建出垃圾目录) */
export function resolveSafeWakeFilePath(
  filePath: string,
  platform: NodeJS.Platform,
  errorCode: 'CONFIG_READ_FAILED' | 'CONFIG_WRITE_FAILED',
  locale?: WakeLocale,
): string {
  if (filePath.trim() === '') {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        '配置文件路径为空 (无法解析家目录, 请传 --config 或设 WAKE_CONFIG)',
        'Configuration file path is empty (cannot resolve home directory; pass --config or set WAKE_CONFIG)',
      ),
    );
  }
  if (/[\\/]$/.test(filePath) || /(?:^|[\\/])\.\.?$/.test(filePath)) {
    throw new WakeError(
      errorCode,
      loc(
        locale,
        `拒绝使用目录或点段路径作为配置文件: ${filePath}`,
        `Refused to use directory or dot-segment path as configuration file: ${filePath}`,
      ),
    );
  }
  checkWakeFileAncestorsSafe(filePath, platform, errorCode, locale);
  const ops = platform === 'win32' ? win32 : posix;
  const resolved = ops.isAbsolute(filePath)
    ? ops.normalize(filePath)
    : ops.resolve(filePath);
  if (resolved !== filePath) {
    checkWakeFileAncestorsSafe(resolved, platform, errorCode, locale);
  }
  return resolved;
}

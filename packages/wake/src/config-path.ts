/**
 * `@iyowei/wake` 配置路径解析与未折叠原始路径祖先链符号链接守卫 (防止 `HOME=""` 退化与 `symlink/..` 逃逸)。
 */
import { lstatSync } from 'node:fs';
import { homedir as osHomedir, userInfo } from 'node:os';
import { dirname, isAbsolute, parse, posix, resolve, win32 } from 'node:path';

import { WakeError } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import type { WakePathContext } from './types.ts';

const WIN32_ABS_PATH_RE = /^(?:[A-Za-z]:[/\\]|\\\\[^\\/]+[/\\][^\\/]+)/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

function safeOsHomeDir(): string {
  const fromOs = osHomedir().trim();
  if (fromOs !== '') return fromOs;
  try {
    return userInfo().homedir.trim();
  } catch {
    return '';
  }
}

/** 解析默认配置文件路径 (POSIX: `~/.config/wake/config.json`; Windows: `%APPDATA%\\wake\\config.json`) */
export function resolveDefaultWakeConfigPath(
  context: WakePathContext = {},
): string {
  const platform = context.platform ?? process.platform;
  const env = context.env ?? process.env;
  const explicitHome = context.homedir?.trim() ?? '';

  const isAbsAny = (p: string): boolean =>
    p.startsWith('/') || WIN32_ABS_PATH_RE.test(p);

  if (platform === 'win32') {
    const appData = env.APPDATA?.trim() ?? '';
    if (appData !== '' && WIN32_ABS_PATH_RE.test(appData)) {
      return win32.join(appData, 'wake', 'config.json');
    }
    const profile = env.USERPROFILE?.trim() ?? '';
    let base = '';
    if (profile !== '' && WIN32_ABS_PATH_RE.test(profile)) {
      base = profile;
    } else if (explicitHome !== '' && isAbsAny(explicitHome)) {
      base = explicitHome;
    } else {
      const osHome = safeOsHomeDir();
      if (isAbsAny(osHome)) base = osHome;
    }
    if (base === '') return '';
    return win32.join(base, 'AppData', 'Roaming', 'wake', 'config.json');
  }

  const xdg = env.XDG_CONFIG_HOME?.trim() ?? '';
  if (xdg !== '' && xdg.startsWith('/')) {
    return posix.join(posix.normalize(xdg), 'wake', 'config.json');
  }
  const envHome = env.HOME?.trim() ?? '';
  let home = '';
  if (explicitHome !== '' && isAbsAny(explicitHome)) {
    home = explicitHome;
  } else if (envHome !== '' && envHome.startsWith('/')) {
    home = envHome;
  } else {
    const osHome = safeOsHomeDir();
    if (isAbsAny(osHome)) home = osHome;
  }
  if (home === '') return '';
  return posix.join(home, '.config', 'wake', 'config.json');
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
  if (isAbsolute(rawPath) || ops.isAbsolute(rawPath)) {
    const rawRoot = (isWin ? win32.parse(rawPath) : parse(rawPath)).root;
    prefix = ops.normalize(rawRoot);
    segments = splitParts(rawPath.slice(rawRoot.length));
  } else {
    const cwd = resolve('.');
    const rawRoot = (isWin ? win32.parse(cwd) : parse(cwd)).root;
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

/** 按原始拼写逐段检查配置父目录及其全部祖先 (绝不词法消去 `symlink/..`) */
export function checkWakeAncestorsSafe(
  dirPath: string,
  platform: NodeJS.Platform,
  errorCode: 'CONFIG_READ_FAILED' | 'CONFIG_WRITE_FAILED',
  locale?: WakeLocale,
): void {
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
  const parent = dirname(filePath);
  checkWakeAncestorsSafe(parent, platform, errorCode, locale);
}

/**
 * 状态目录与敏感文件祖先链符号链接守卫 (防止经符号链接重定向覆盖任意系统文件或泄露凭据)。
 */
import { lstatSync } from 'node:fs';
import { dirname, isAbsolute, parse, posix, resolve, win32 } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { ConfigError } from './types.ts';

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;

function assertDirComponentSafe(current: string, locale?: CoddLocale): void {
  try {
    const st = lstatSync(current);
    if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new ConfigError(
        loc(
          locale,
          `拒绝经由符号链接或非目录路径访问状态目录: ${current}`,
          `Refused to access state directory via symlink or non-directory path: ${current}`,
        ),
      );
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (err instanceof ConfigError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        locale,
        `检查状态目录安全状态失败 (${current}): ${detail}`,
        `Failed to inspect state directory safety (${current}): ${detail}`,
      ),
    );
  }
}

function collectRawDirChain(
  rawPath: string,
  platform: NodeJS.Platform,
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

/** 校验目标目录及其所有祖先不含符号链接 (按原始路径逐段检查, 防 `symlink/..` 词法逃逸) */
export function assertSafeStateDir(
  dirPath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void {
  if (platform === 'win32' && WIN32_DRIVE_REL_RE.test(dirPath)) {
    throw new ConfigError(
      loc(
        locale,
        `拒绝经由不安全盘符相对路径访问状态目录: ${dirPath}`,
        `Refused to access state directory via drive-relative path: ${dirPath}`,
      ),
    );
  }
  for (const current of collectRawDirChain(dirPath, platform)) {
    if (platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(current)) {
      continue;
    }
    assertDirComponentSafe(current, locale);
  }
}

/** 校验状态/凭据文件路径本身非符号链接且祖先链安全 */
export function assertSafeStateFile(
  filePath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void {
  if (platform === 'win32' && WIN32_DRIVE_REL_RE.test(filePath)) {
    throw new ConfigError(
      loc(
        locale,
        `拒绝经由不安全盘符相对路径访问状态文件: ${filePath}`,
        `Refused to access state file via drive-relative path: ${filePath}`,
      ),
    );
  }
  assertSafeStateDir(dirname(filePath), locale, platform);
  try {
    const st = lstatSync(filePath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new ConfigError(
        loc(
          locale,
          `拒绝读写符号链接或非常规状态文件: ${filePath}`,
          `Refused to read or write symlink or non-regular state file: ${filePath}`,
        ),
      );
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (err instanceof ConfigError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        locale,
        `检查状态文件安全状态失败 (${filePath}): ${detail}`,
        `Failed to inspect state file safety (${filePath}): ${detail}`,
      ),
    );
  }
}

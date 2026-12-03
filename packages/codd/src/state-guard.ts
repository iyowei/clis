/**
 * 状态目录与敏感文件祖先链符号链接守卫 (防止经符号链接重定向覆盖任意系统文件或泄露凭据)。
 */
import { lstatSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { ConfigError } from './types.ts';

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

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

/** 校验目标目录及其所有祖先不含符号链接 (macOS 系统根软链 /var /tmp /etc 除外) */
export function assertSafeStateDir(
  dirPath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void {
  let current = resolve(dirPath);
  for (;;) {
    if (!(platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(current))) {
      assertDirComponentSafe(current, locale);
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
}

/** 校验状态/凭据文件路径本身非符号链接且祖先链安全 */
export function assertSafeStateFile(
  filePath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void {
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

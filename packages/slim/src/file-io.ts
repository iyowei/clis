/**
 * slim 文件落盘与目标映射公共原语: 原子写入（0600+wx 临时文件与权限继承）与输出路径冲突检测。
 */
import { randomBytes } from 'node:crypto';
import { chmod, mkdir, rename, rm, writeFile } from 'node:fs/promises';
import { basename, dirname, join } from 'node:path';

import { SlimError } from './errors.ts';
import type { SlimLocale } from './types.ts';

function msg(locale: SlimLocale, zh: string, en: string): string {
  return locale === 'zh' ? zh : en;
}

export function pathKey(absPath: string): string {
  return process.platform === 'win32' ? absPath.toLowerCase() : absPath;
}

const WINDOWS_RENAME_RETRY_CODES = new Set(['EPERM', 'EACCES', 'EBUSY']);

/** 原子写入文件（同目录临时文件 + rename，含 Windows NTFS 短暂占用退避重试） */
export async function writeFileAtomic(
  targetPath: string,
  data: Buffer,
  mode = 0o644,
): Promise<void> {
  const dir = dirname(targetPath);
  await mkdir(dir, { recursive: true });
  const tmpPath = join(
    dir,
    `.${basename(targetPath)}.slim-${randomBytes(6).toString('hex')}.tmp`,
  );
  try {
    // 临时文件 0600 + wx 独占创建: 防共享目录预置软链/同名临时文件被写穿与权限窗口期过宽
    await writeFile(tmpPath, data, { flag: 'wx', mode: 0o600 });
    try {
      await chmod(tmpPath, mode);
    } catch {
      // 平台不支持 chmod 时保留 0600 安全默认
    }
    const maxAttempts = process.platform === 'win32' ? 5 : 1;
    for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
      try {
        await rename(tmpPath, targetPath);
        return;
      } catch (error) {
        const code = (error as NodeJS.ErrnoException | null)?.code;
        if (
          attempt < maxAttempts &&
          code !== undefined &&
          WINDOWS_RENAME_RETRY_CODES.has(code)
        ) {
          await new Promise<void>((r) => setTimeout(r, attempt * 25));
          continue;
        }
        throw error;
      }
    }
  } catch (error) {
    await rm(tmpPath, { force: true }).catch(() => undefined);
    throw error;
  }
}

export interface TargetPair {
  input: string;
  output: string;
}

/** 拦截多个输入映射到同一输出路径的并发覆盖竞态 (如多目录同名文件汇入同一 --out 目录) */
export function assertUniqueOutputTargets(
  pairs: TargetPair[],
  locale: SlimLocale,
): TargetPair[] {
  const outputOwners = new Map<string, string>();
  for (const pair of pairs) {
    const key = pathKey(pair.output);
    const owner = outputOwners.get(key);
    if (owner !== undefined && pathKey(owner) !== pathKey(pair.input)) {
      throw new SlimError(
        'INVALID_ARGUMENT',
        msg(
          locale,
          `多个输入文件映射到同一输出路径 (并发覆盖冲突): "${pair.output}" (${owner} 与 ${pair.input})`,
          `Multiple inputs map to the same output path (concurrent overwrite conflict): "${pair.output}" (${owner} and ${pair.input})`,
        ),
      );
    }
    outputOwners.set(key, pair.input);
  }
  return pairs;
}

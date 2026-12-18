/**
 * 原子落盘: 先把字节写入目标同目录的临时文件再 rename, 失败不留半成品。
 * - 目标是符号链接时写穿到真实文件 (保留链接), 已存在文件的权限位被继承;
 * - 所有 IO 错误统一映射为 `WRITE_FAILED`; 取消信号在落盘前与 rename 前各检查一次。
 */
import { randomBytes } from 'node:crypto';
import { unlinkSync } from 'node:fs';
import {
  chmod,
  mkdir,
  realpath,
  rename,
  rm,
  stat,
  writeFile,
} from 'node:fs/promises';
import { dirname, join } from 'node:path';

import {
  WatermarkError,
  type WatermarkLocale,
  errorMessage,
  loc,
  throwIfAborted,
} from './errors.ts';

function writeFailed(
  locale: WatermarkLocale | undefined,
  zh: string,
  en: string,
  cause: unknown,
): WatermarkError {
  return new WatermarkError('WRITE_FAILED', loc(locale, zh, en), { cause });
}

/** 若目标已存在则解析符号链接得到真实路径, 否则原样返回 */
async function resolveTarget(output: string): Promise<string> {
  try {
    return await realpath(output);
  } catch {
    return output;
  }
}

/** 原子写入 `data` 到 `output` (目标为符号链接时写穿真实文件) */
export async function writeAtomically(
  output: string,
  data: Uint8Array,
  locale: WatermarkLocale | undefined,
  signal: AbortSignal | undefined,
): Promise<void> {
  const target = await resolveTarget(output);
  const dir = dirname(target);
  try {
    await mkdir(dir, { recursive: true });
  } catch (error) {
    throw writeFailed(
      locale,
      `无法创建输出目录: ${dir} (${errorMessage(error)})`,
      `Cannot create output directory: ${dir} (${errorMessage(error)})`,
      error,
    );
  }
  throwIfAborted(signal, locale);
  const tmp = join(dir, `.${randomBytes(6).toString('hex')}.wm.tmp`);
  // 进程在写入窗口内被 process.exit() 终止 (含 CLI 的 SIGINT / SIGTERM 处理) 时同步清理临时文件
  const cleanupOnExit = (): void => {
    try {
      unlinkSync(tmp);
    } catch {
      // 已 rename 或已清理
    }
  };
  process.once('exit', cleanupOnExit);
  try {
    // 临时文件以 0600 + wx 独占创建: 防止共享目录预置软链/同名文件被写穿, 也避免写入窗口期权限过宽
    await writeFile(tmp, data, { flag: 'wx', mode: 0o600 });
    let targetMode = 0o644;
    try {
      targetMode = (await stat(target)).mode % 0o10000;
    } catch {
      // 目标尚不存在: 新文件沿用常规 0644 权限
    }
    try {
      await chmod(tmp, targetMode);
    } catch {
      // 平台不支持 chmod 时保留 0600 安全默认
    }
    throwIfAborted(signal, locale);
    await rename(tmp, target);
  } catch (error) {
    await rm(tmp, { force: true }).catch(() => undefined);
    if (error instanceof WatermarkError) throw error;
    throw writeFailed(
      locale,
      `无法写入输出文件: ${target} (${errorMessage(error)})`,
      `Cannot write output file: ${target} (${errorMessage(error)})`,
      error,
    );
  } finally {
    process.removeListener('exit', cleanupOnExit);
  }
}

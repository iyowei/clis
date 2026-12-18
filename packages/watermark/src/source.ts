/**
 * 图片来源读取: 本地路径 / `file:` URL / `http(s)` URL / 内存字节, 统一产出字节并附带来源后缀。
 * 远程取数带超时、体积上限与取消信号, 错误统一映射为 `WatermarkError`。
 */
import { readFile, stat } from 'node:fs/promises';
import { extname } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  WatermarkError,
  type WatermarkLocale,
  errorMessage,
  loc,
} from './errors.ts';
import type { ImageSource } from './types.ts';

/** 单个输入图片的体积上限 (字节), 远程取数与本地读取共用 */
export const MAX_INPUT_BYTES = 128 * 1024 * 1024;
/** 单张输入图片的像素上限 (约 256 MiB 解码后 RGBA 峰值, 覆盖 8K 画布同时防解压炸弹 OOM) */
export const MAX_INPUT_PIXELS = 64_000_000;

export interface LoadedImage {
  bytes: Uint8Array;
  /** 来源后缀 (含点, 小写), 内存字节为空串 */
  ext: string;
  /** 面向用户的来源描述 (路径 / URL / `<buffer>`) */
  label: string;
}

export interface LoadContext {
  locale: WatermarkLocale | undefined;
  signal: AbortSignal | undefined;
  fetchTimeoutMs: number;
  allowRemote: boolean;
}

const REMOTE_RE = /^https?:\/\//i;
const FILE_URL_RE = /^file:\/\//i;

function tooLarge(label: string, ctx: LoadContext): WatermarkError {
  return new WatermarkError(
    'INPUT_TOO_LARGE',
    loc(
      ctx.locale,
      `输入图片过大 (上限 ${MAX_INPUT_BYTES / 1024 / 1024} MiB): ${label}`,
      `Input image too large (limit ${MAX_INPUT_BYTES / 1024 / 1024} MiB): ${label}`,
    ),
  );
}

/** 面向消息的 URL 脱敏: 仅保留 origin + pathname, 去掉凭据、查询串与片段 */
export function redactUrl(raw: string): string {
  try {
    const u = new URL(raw);
    return `${u.origin}${u.pathname}`;
  } catch {
    return '<invalid url>';
  }
}

async function readRemote(url: string, ctx: LoadContext): Promise<LoadedImage> {
  if (!ctx.allowRemote) {
    throw new WatermarkError(
      'INVALID_ARGUMENT',
      loc(
        ctx.locale,
        `已禁用远程图片 (allowRemote: false): ${redactUrl(url)}`,
        `Remote images are disabled (allowRemote: false): ${redactUrl(url)}`,
      ),
    );
  }
  const shown = redactUrl(url);
  const timeoutValue = ctx.fetchTimeoutMs;
  if (
    !Number.isFinite(timeoutValue) ||
    timeoutValue <= 0 ||
    timeoutValue > 2_147_483_647
  ) {
    throw new WatermarkError(
      'INVALID_ARGUMENT',
      loc(
        ctx.locale,
        `fetchTimeoutMs 必须是 1..2147483647 之间的有限毫秒数, 收到: ${String(timeoutValue)}`,
        `fetchTimeoutMs must be a finite number of milliseconds within 1..2147483647, got: ${String(timeoutValue)}`,
      ),
    );
  }
  const fail = (detail: string): WatermarkError =>
    new WatermarkError(
      'FETCH_FAILED',
      loc(
        ctx.locale,
        `获取远程图片失败: ${shown} (${detail})`,
        `Failed to fetch remote image: ${shown} (${detail})`,
      ),
    );
  try {
    const timeout = AbortSignal.timeout(timeoutValue);
    const signal =
      ctx.signal === undefined
        ? timeout
        : AbortSignal.any([ctx.signal, timeout]);
    const res = await fetch(url, { signal, redirect: 'follow' });
    if (!res.ok) {
      await res.body?.cancel().catch(() => undefined);
      throw fail(`HTTP ${res.status}`);
    }
    const declared = Number(res.headers.get('content-length') ?? 0);
    if (declared > MAX_INPUT_BYTES) {
      await res.body?.cancel().catch(() => undefined);
      throw tooLarge(shown, ctx);
    }
    const chunks: Uint8Array[] = [];
    let total = 0;
    const reader = res.body?.getReader();
    if (reader === undefined) throw fail('empty body');
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > MAX_INPUT_BYTES) {
        await reader.cancel();
        throw tooLarge(shown, ctx);
      }
      chunks.push(value);
    }
    const bytes = new Uint8Array(total);
    let at = 0;
    for (const chunk of chunks) {
      bytes.set(chunk, at);
      at += chunk.byteLength;
    }
    let pathname = '';
    try {
      pathname = new URL(url).pathname;
    } catch {
      pathname = '';
    }
    return { bytes, ext: extname(pathname).toLowerCase(), label: shown };
  } catch (error) {
    if (error instanceof WatermarkError) throw error;
    if (ctx.signal?.aborted === true) {
      throw new WatermarkError(
        'CANCELLED',
        loc(ctx.locale, '操作已取消', 'Operation cancelled'),
      );
    }
    throw fail(errorMessage(error));
  }
}

async function readLocal(path: string, ctx: LoadContext): Promise<LoadedImage> {
  try {
    const info = await stat(path);
    if (!info.isFile()) {
      throw new WatermarkError(
        'INPUT_READ_FAILED',
        loc(
          ctx.locale,
          `输入不是普通文件: ${path}`,
          `Input is not a regular file: ${path}`,
        ),
      );
    }
    if (info.size > MAX_INPUT_BYTES) throw tooLarge(path, ctx);
    const bytes = await readFile(path, { signal: ctx.signal });
    if (bytes.byteLength > MAX_INPUT_BYTES) throw tooLarge(path, ctx);
    return { bytes, ext: extname(path).toLowerCase(), label: path };
  } catch (error) {
    if (error instanceof WatermarkError) throw error;
    const code = (error as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') {
      throw new WatermarkError(
        'INPUT_NOT_FOUND',
        loc(
          ctx.locale,
          `找不到图片文件: ${path}`,
          `Image file not found: ${path}`,
        ),
        { cause: error },
      );
    }
    if (code === 'ABORT_ERR') {
      throw new WatermarkError(
        'CANCELLED',
        loc(ctx.locale, '操作已取消', 'Operation cancelled'),
      );
    }
    throw new WatermarkError(
      'INPUT_READ_FAILED',
      loc(
        ctx.locale,
        `无法读取图片: ${path} (${errorMessage(error)})`,
        `Cannot read image: ${path} (${errorMessage(error)})`,
      ),
      { cause: error },
    );
  }
}

function fileUrlToPath(url: string | URL, ctx: LoadContext): string {
  try {
    const parsed = url instanceof URL ? url : new URL(url);
    if (
      parsed.hostname !== '' &&
      parsed.hostname.toLowerCase() !== 'localhost'
    ) {
      throw new Error(
        `Remote file: URL host is not allowed (${parsed.hostname})`,
      );
    }
    return fileURLToPath(parsed);
  } catch (error) {
    throw new WatermarkError(
      'INVALID_ARGUMENT',
      loc(
        ctx.locale,
        `file: URL 无效: ${errorMessage(error)}`,
        `Invalid file: URL: ${errorMessage(error)}`,
      ),
      { cause: error },
    );
  }
}

/** 统一读取图片来源 */
export async function loadImage(
  source: ImageSource,
  ctx: LoadContext,
): Promise<LoadedImage> {
  if (source instanceof Uint8Array) {
    if (source.byteLength === 0) {
      throw new WatermarkError(
        'INPUT_READ_FAILED',
        loc(ctx.locale, '输入图片字节为空', 'Input image bytes are empty'),
      );
    }
    return { bytes: source, ext: '', label: '<buffer>' };
  }
  if (source instanceof URL) {
    if (source.protocol === 'file:')
      return readLocal(fileUrlToPath(source, ctx), ctx);
    return readRemote(source.href, ctx);
  }
  if (typeof source !== 'string' || source === '') {
    throw new WatermarkError(
      'INVALID_ARGUMENT',
      loc(
        ctx.locale,
        '图片来源必须是非空路径、URL 或字节',
        'Image source must be a non-empty path, URL or bytes',
      ),
    );
  }
  if (REMOTE_RE.test(source)) return readRemote(source, ctx);
  if (FILE_URL_RE.test(source))
    return readLocal(fileUrlToPath(source, ctx), ctx);
  return readLocal(source, ctx);
}

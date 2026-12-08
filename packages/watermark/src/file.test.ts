/**
 * `watermark()` 落盘语义单测: 目录创建、原子写入、原地覆盖、来源类型 (路径 / URL / 远程) 与错误码。
 */
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { type Server, createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

import {
  RED,
  WHITE,
  decodeRgba,
  near,
  pixelAt,
  solidPng,
  solidRgbPng,
} from '../test/helpers.ts';
import { isWatermarkError } from './errors.ts';
import { watermark } from './watermark.ts';

let dir = '';
let markPath = '';
let paperPath = '';
let server: Server;
let base = '';
let markBytes: Uint8Array;
let paperBytes: Uint8Array;

beforeAll(async () => {
  dir = mkdtempSync(join(tmpdir(), 'wm-api-'));
  markBytes = await solidPng(6, 6, RED);
  paperBytes = await solidRgbPng(30, 20, { r: 255, g: 255, b: 255 });
  markPath = join(dir, 'mark.png');
  paperPath = join(dir, 'paper.png');
  writeFileSync(markPath, markBytes);
  writeFileSync(paperPath, paperBytes);
  server = createServer((req, res) => {
    if (req.url === '/mark.png') {
      res.setHeader('content-type', 'image/png');
      res.end(markBytes);
    } else if (req.url === '/paper.png?x=1') {
      res.end(paperBytes);
    } else if (req.url === '/slow') {
      setTimeout(() => res.end(markBytes), 2_000);
    } else {
      res.statusCode = 404;
      res.end('nope');
    }
  });
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok));
  base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}, 30_000);

afterAll(() => {
  server.closeAllConnections();
  server.close();
  rmSync(dir, { recursive: true, force: true });
}, 30_000);

async function codeOf(p: Promise<unknown>): Promise<string> {
  try {
    await p;
  } catch (error) {
    return isWatermarkError(error) ? error.code : `NON_WM:${String(error)}`;
  }
  return 'NO_ERROR';
}

describe('落盘', () => {
  test('自动创建多级输出目录, 返回绝对路径与信息, 且不留临时文件', async () => {
    const out = join(dir, 'a', 'b', 'c');
    const res = await watermark(markPath, paperPath, {
      gap: 0,
      mark: { position: 'top-left' },
      output: { path: out, filename: 'r.png' },
    });
    expect(res.output).toBe(join(out, 'r.png'));
    expect(res.bytes).toBe(readFileSync(res.output).byteLength);
    expect(readdirSync(out)).toEqual(['r.png']);
    const img = await decodeRgba(readFileSync(res.output));
    expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
    expect(near(pixelAt(img, 10, 10), WHITE, 0)).toBe(true);
  });

  test('缺省输出: cwd 下 output.<画布后缀>', async () => {
    const cwd = process.cwd();
    const work = join(dir, 'cwd');
    mkdirSync(work);
    process.chdir(work);
    try {
      const res = await watermark(markPath, paperPath);
      expect(res.output.endsWith(join('cwd', 'output.png'))).toBe(true);
    } finally {
      process.chdir(cwd);
    }
  });

  test('原地覆盖画布 (输出与输入同路径) 成功', async () => {
    const copy = join(dir, 'inplace.png');
    writeFileSync(copy, paperBytes);
    await watermark(markPath, copy, {
      gap: 0,
      mark: { position: 'top-left' },
      output: { path: dir, filename: 'inplace.png' },
    });
    const img = await decodeRgba(readFileSync(copy));
    expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
  });

  test('输出目标是已存在的目录: WRITE_FAILED, 临时文件被清理', async () => {
    const out = join(dir, 'isdir');
    mkdirSync(join(out, 'x.png'), { recursive: true });
    const code = await codeOf(
      watermark(markPath, paperPath, {
        output: { path: out, filename: 'x.png' },
      }),
    );
    expect(code).toBe('WRITE_FAILED');
    expect(readdirSync(out)).toEqual(['x.png']);
  });

  test('输出目录路径被普通文件占用: WRITE_FAILED', async () => {
    const blocker = join(dir, 'blocker');
    writeFileSync(blocker, 'x');
    const code = await codeOf(
      watermark(markPath, paperPath, {
        output: { path: join(blocker, 'sub'), filename: 'x.png' },
      }),
    );
    expect(code).toBe('WRITE_FAILED');
  });
});

describe('来源', () => {
  test('字节 / file: URL / URL 对象 / file: 字符串', async () => {
    const out = { path: join(dir, 'src'), filename: 'o.png' };
    for (const mark of [
      markBytes,
      pathToFileURL(markPath),
      pathToFileURL(markPath).href,
    ]) {
      const res = await watermark(mark as never, paperBytes, { output: out });
      expect(res.width).toBe(30);
    }
  });

  test('http(s) 远程水印与画布 (含查询串后缀推断)', async () => {
    const res = await watermark(`${base}/mark.png`, `${base}/paper.png?x=1`, {
      output: { path: join(dir, 'remote') },
    });
    expect(res.output.endsWith('output.png')).toBe(true);
  });

  test('远程 404 / 超时 / 取消', async () => {
    expect(await codeOf(watermark(`${base}/missing.png`, paperPath))).toBe(
      'FETCH_FAILED',
    );
    expect(
      await codeOf(
        watermark(`${base}/slow`, paperPath, { fetchTimeoutMs: 100 }),
      ),
    ).toBe('FETCH_FAILED');
    const ac = new AbortController();
    ac.abort();
    expect(
      await codeOf(watermark(markPath, paperPath, { signal: ac.signal })),
    ).toBe('CANCELLED');
    const ac2 = new AbortController();
    const p = watermark(`${base}/slow`, paperPath, { signal: ac2.signal });
    setTimeout(() => ac2.abort(), 50);
    expect(await codeOf(p)).toBe('CANCELLED');
  });
});

describe('错误码', () => {
  test('文件不存在 / 是目录 / 垃圾字节 / 空字节 / 空来源', async () => {
    expect(await codeOf(watermark(join(dir, 'nope.png'), paperPath))).toBe(
      'INPUT_NOT_FOUND',
    );
    expect(await codeOf(watermark(markPath, dir))).toBe('INPUT_READ_FAILED');
    expect(
      await codeOf(watermark(new Uint8Array([1, 2, 3, 4, 5]), paperPath)),
    ).toBe('UNSUPPORTED_FORMAT');
    writeFileSync(join(dir, 'fake.png'), 'this is not a png');
    expect(await codeOf(watermark(join(dir, 'fake.png'), paperPath))).toBe(
      'UNSUPPORTED_FORMAT',
    );
    expect(await codeOf(watermark(new Uint8Array(0), paperPath))).toBe(
      'INPUT_READ_FAILED',
    );
    expect(await codeOf(watermark('', paperPath))).toBe('INVALID_ARGUMENT');
  });

  test('非法选项在读盘前即失败 (INVALID_ARGUMENT)', async () => {
    expect(
      await codeOf(
        watermark(join(dir, 'nope.png'), paperPath, { mark: { opacity: 2 } }),
      ),
    ).toBe('INVALID_ARGUMENT');
  });

  test('错误文案随 locale 切换', async () => {
    const zh = await watermark(join(dir, 'nope.png'), paperPath).catch(
      (e: Error) => e.message,
    );
    const en = await watermark(join(dir, 'nope.png'), paperPath, {
      locale: 'en',
    }).catch((e: Error) => e.message);
    expect(zh).toContain('找不到图片文件');
    expect(en).toContain('Image file not found');
  });

  test('损坏的图片 (合法头 + 截断数据) 不崩溃: 要么报错要么输出, 不抛非 WatermarkError', async () => {
    const truncated = paperBytes.slice(0, Math.floor(paperBytes.length / 2));
    const code = await codeOf(
      watermark(markPath, truncated, { output: { path: join(dir, 'trunc') } }),
    );
    expect(code.startsWith('NON_WM')).toBe(false);
  });
});

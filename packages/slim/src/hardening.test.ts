/**
 * slim 性能与加固回归: 原生引擎按需加载、就地权限保留、输入体积/像素上限与输出路径冲突拦截。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { chmodSync, statSync } from 'node:fs';
import {
  mkdir,
  mkdtemp,
  readFile,
  rm,
  truncate,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { crc32 } from 'node:zlib';

import sharp from 'sharp';

import {
  MAX_INPUT_BYTES,
  MAX_INPUT_PIXELS,
  isSlimError,
  slim,
  slimBuffer,
  slimFile,
  verifyPixelBitExact,
} from './index.ts';

const SRC_DIR = dirname(fileURLToPath(import.meta.url));
const POSIX = process.platform !== 'win32';

/** 构造仅含合法 IHDR 的超大尺寸 PNG, 用于触发像素上限保护 */
function hugePngHeader(width: number, height: number): Buffer {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  const chunk = (type: string, data: Buffer): Buffer => {
    const typeBuf = Buffer.from(type, 'ascii');
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length, 0);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
    return Buffer.concat([len, typeBuf, data, crc]);
  };
  return Buffer.concat([
    signature,
    chunk('IHDR', ihdr),
    chunk('IDAT', Buffer.from([0x78, 0x9c, 0x63, 0, 0, 0, 2, 0, 1])),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

async function makeGradientPng(width = 96, height = 96): Promise<Buffer> {
  const rgba = Buffer.alloc(width * height * 4);
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const i = (y * width + x) * 4;
      rgba[i] = Math.round((x * 255) / width);
      rgba[i + 1] = Math.round((y * 255) / height);
      rgba[i + 2] = (x * 7 + y * 13) % 256;
      rgba[i + 3] = 255;
    }
  }
  return sharp(rgba, { raw: { width, height, channels: 4 } })
    .png({ compressionLevel: 0 })
    .toBuffer();
}

describe('@iyowei/slim 性能与加固', () => {
  test('入口导入与参数校验不加载原生图像引擎, 首次编解码才按需加载', async () => {
    const enginesUrl = pathToFileURL(join(SRC_DIR, 'engines.ts')).href;
    const indexUrl = pathToFileURL(join(SRC_DIR, 'index.ts')).href;
    const lazyScript = `
      import * as engines from ${JSON.stringify(enginesUrl)};
      const before = { sharp: engines.isSharpLoaded(), napi: engines.isNapiImageLoaded() };
      const api = await import(${JSON.stringify(indexUrl)});
      api.normalizeSlimOptions({ concurrency: 1 });
      const afterImport = { sharp: engines.isSharpLoaded(), napi: engines.isNapiImageLoaded() };
      process.stdout.write(JSON.stringify({ before, afterImport }));
    `;
    const lazyRes = spawnSync(process.execPath, ['-e', lazyScript], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(lazyRes.stderr).toBe('');
    expect(lazyRes.status).toBe(0);
    const lazyOut = JSON.parse(lazyRes.stdout) as {
      before: { sharp: boolean; napi: boolean };
      afterImport: { sharp: boolean; napi: boolean };
    };
    expect(lazyOut.before).toEqual({ sharp: false, napi: false });
    expect(lazyOut.afterImport).toEqual({ sharp: false, napi: false });

    const tinyPng = (
      await sharp({
        create: {
          width: 2,
          height: 2,
          channels: 4,
          background: { r: 1, g: 2, b: 3, alpha: 1 },
        },
      })
        .png()
        .toBuffer()
    ).toString('base64');
    const loadScript = `
      import * as engines from ${JSON.stringify(enginesUrl)};
      const api = await import(${JSON.stringify(indexUrl)});
      const png = Buffer.from(${JSON.stringify(tinyPng)}, 'base64');
      const same = await api.verifyPixelBitExact(png, png, 'raw');
      const afterVerify = { sharp: engines.isSharpLoaded(), napi: engines.isNapiImageLoaded() };
      const out = await api.optimizeLosslessPng(png);
      const afterOptimize = { sharp: engines.isSharpLoaded(), napi: engines.isNapiImageLoaded() };
      process.stdout.write(JSON.stringify({ same, afterVerify, afterOptimize, bytes: out.length }));
    `;
    const loadRes = spawnSync(process.execPath, ['-e', loadScript], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(loadRes.stderr).toBe('');
    expect(loadRes.status).toBe(0);
    const loadOut = JSON.parse(loadRes.stdout) as {
      same: boolean;
      afterVerify: { sharp: boolean; napi: boolean };
      afterOptimize: { sharp: boolean; napi: boolean };
      bytes: number;
    };
    expect(loadOut.same).toBe(true);
    expect(loadOut.afterVerify).toEqual({ sharp: true, napi: false });
    expect(loadOut.afterOptimize).toEqual({ sharp: true, napi: true });
    expect(loadOut.bytes).toBeGreaterThan(0);
  }, 60_000);

  test.skipIf(!POSIX)(
    'slimFile 就地压缩保留原文件权限位 (0600) 且不残留临时文件',
    async () => {
      const root = await mkdtemp(join(tmpdir(), 'slim-mode-'));
      try {
        const file = join(root, 'private.png');
        const png = await makeGradientPng();
        await writeFile(file, png);
        chmodSync(file, 0o600);

        const res = await slimFile(file);
        expect(res.optimized).toBe(true);
        expect(res.written).toBe(true);
        expect(statSync(file).mode % 0o1000).toBe(0o600);
        expect((await readFile(file)).length).toBe(res.outputBytes);
        expect(await verifyPixelBitExact(png, await readFile(file))).toBe(true);
      } finally {
        await rm(root, { recursive: true, force: true });
      }
    },
    60_000,
  );

  test('输入体积与像素上限护栏在读取/编码前生效', async () => {
    expect(MAX_INPUT_BYTES).toBeLessThanOrEqual(128 * 1024 * 1024);
    expect(MAX_INPUT_PIXELS).toBeLessThanOrEqual(64_000_000);
    const root = await mkdtemp(join(tmpdir(), 'slim-limits-'));
    try {
      const hugeFile = join(root, 'huge.png');
      await writeFile(hugeFile, '');
      await truncate(hugeFile, MAX_INPUT_BYTES + 1);
      try {
        await slimFile(hugeFile);
        expect.unreachable();
      } catch (error) {
        expect(isSlimError(error)).toBe(true);
        if (isSlimError(error)) expect(error.code).toBe('INVALID_ARGUMENT');
      }
      try {
        await slimBuffer(hugePngHeader(10_000, 7_000));
        expect.unreachable();
      } catch (error) {
        expect(isSlimError(error)).toBe(true);
        if (isSlimError(error)) expect(error.code).toBe('INVALID_ARGUMENT');
      }
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }, 60_000);

  test('多个输入映射到同一输出路径时在编码前拒绝并发覆盖', async () => {
    const root = await mkdtemp(join(tmpdir(), 'slim-collision-'));
    try {
      const dirA = join(root, 'a');
      const dirB = join(root, 'b');
      const outDir = join(root, 'out');
      await mkdir(dirA, { recursive: true });
      await mkdir(dirB, { recursive: true });
      const png = await makeGradientPng(32, 32);
      await writeFile(join(dirA, 'same.png'), png);
      await writeFile(join(dirB, 'same.png'), png);
      try {
        await slim([dirA, dirB], { out: outDir, dryRun: true });
        expect.unreachable();
      } catch (error) {
        expect(isSlimError(error)).toBe(true);
        if (isSlimError(error)) expect(error.code).toBe('INVALID_ARGUMENT');
      }
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }, 60_000);
});

import { describe, expect, test } from 'bun:test';

import {
  mkdir,
  mkdtemp,
  readFile,
  rm,
  stat,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import sharp from 'sharp';

import {
  SlimError,
  isSlimError,
  normalizeSlimOptions,
  optimizeLosslessJpeg,
  optimizeLosslessPng,
  slim,
  slimBuffer,
  slimFile,
  verifyPixelBitExact,
} from './index.ts';

async function fileExists(p: string): Promise<boolean> {
  try {
    await stat(p);
    return true;
  } catch {
    return false;
  }
}

async function makeNoisyRgbaPng(
  width = 192,
  height = 192,
): Promise<{
  png: Buffer;
  rawRgba: Buffer;
}> {
  const rawRgba = Buffer.alloc(width * height * 4);
  let seed = 610840033;
  const nextByte = (): number => {
    seed = (seed * 1664525 + 1013904223) % 4294967296;
    return Math.floor(seed / 16777216) % 256;
  };
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const i = (y * width + x) * 4;
      rawRgba[i] = Math.min(
        255,
        Math.floor((x * 230) / width) + (nextByte() % 16),
      );
      rawRgba[i + 1] = Math.min(
        255,
        Math.floor((y * 230) / height) + (nextByte() % 16),
      );
      rawRgba[i + 2] = Math.min(
        255,
        Math.floor(((x + y) * 115) / (width + height)) + (nextByte() % 16),
      );
      rawRgba[i + 3] = y < height / 2 ? 255 : 210;
    }
  }
  const png = await sharp(rawRgba, {
    raw: { width, height, channels: 4 },
  })
    .png({ compressionLevel: 6 })
    .toBuffer();
  return { png, rawRgba };
}

async function makeBaselineJpegWithIccAndExif(
  width = 256,
  height = 256,
): Promise<Buffer> {
  const raw = Buffer.alloc(width * height * 3);
  let seed = 1369949145;
  const nextByte = (): number => {
    seed = (seed * 1664525 + 1013904223) % 4294967296;
    return Math.floor(seed / 16777216) % 256;
  };
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const i = (y * width + x) * 3;
      const wave = Math.sin(x * 0.17) * Math.cos(y * 0.13) * 40;
      const noise = (nextByte() % 32) - 16;
      raw[i] = Math.max(
        0,
        Math.min(255, Math.round((x / width) * 180 + 40 + wave + noise)),
      );
      raw[i + 1] = Math.max(
        0,
        Math.min(255, Math.round((y / height) * 180 + 35 - wave + noise)),
      );
      raw[i + 2] = Math.max(
        0,
        Math.min(
          255,
          Math.round(((x + y) / (width + height)) * 160 + 45 + noise),
        ),
      );
    }
  }
  const base = await sharp(raw, { raw: { width, height, channels: 3 } })
    .jpeg({ quality: 92, progressive: false })
    .toBuffer();

  const iccPayload = Buffer.concat([
    Buffer.from('ICC_PROFILE\0\x01\x01', 'ascii'),
    Buffer.alloc(128, 0x37),
  ]);
  const app2 = Buffer.alloc(4 + iccPayload.length);
  app2[0] = 0xff;
  app2[1] = 0xe2;
  app2.writeUInt16BE(2 + iccPayload.length, 2);
  iccPayload.copy(app2, 4);

  const exifPayload = Buffer.concat([
    Buffer.from('Exif\0\0', 'ascii'),
    Buffer.alloc(2048, 0x20),
  ]);
  const app1 = Buffer.alloc(4 + exifPayload.length);
  app1[0] = 0xff;
  app1[1] = 0xe1;
  app1.writeUInt16BE(2 + exifPayload.length, 2);
  exifPayload.copy(app1, 4);

  return Buffer.concat([base.subarray(0, 2), app1, app2, base.subarray(2)]);
}

describe('@iyowei/slim core', () => {
  test('optimizeLosslessPng 双引擎竞速在 100% 像素逐比特一致前提下超越纯 sharp L9', async () => {
    const { png, rawRgba } = await makeNoisyRgbaPng();
    const sharpL9 = await sharp(png)
      .png({ compressionLevel: 9, adaptiveFiltering: true, palette: false })
      .toBuffer();
    const out = await optimizeLosslessPng(png);

    expect(out.length).toBeLessThan(png.length);
    expect(out.length).toBeLessThan(sharpL9.length);
    const decoded = await sharp(out).ensureAlpha().raw().toBuffer();
    expect(decoded.equals(rawRgba)).toBe(true);
  }, 60_000);

  test('optimizeLosslessJpeg 零二次量化转渐进式并完整保留 APP2 ICC 色域', async () => {
    const jpeg = await makeBaselineJpegWithIccAndExif();
    const beforeMeta = await sharp(jpeg).metadata();
    expect(beforeMeta.isProgressive).toBe(false);
    expect(beforeMeta.icc?.length).toBe(128);

    const out = await optimizeLosslessJpeg(jpeg);
    const afterMeta = await sharp(out).metadata();

    expect(out.length).toBeLessThan(jpeg.length);
    expect(afterMeta.isProgressive).toBe(true);
    expect(afterMeta.icc?.equals(beforeMeta.icc!)).toBe(true);
    expect(await verifyPixelBitExact(jpeg, out, 'raw')).toBe(true);
  }, 60_000);

  test('slimBuffer 默认无损压缩 PNG 并生成全链路 100% 数学无损衍生变体', async () => {
    const { png, rawRgba } = await makeNoisyRgbaPng();
    const res = await slimBuffer(png, { variants: true, verify: true });

    expect(res.format).toBe('png');
    expect(res.lossless).toBe(true);
    expect(res.verified).toBe(true);
    expect(res.optimized).toBe(true);
    expect(res.outputBytes).toBeLessThan(res.rawBytes);
    expect(res.variants.webp).toBeDefined();
    expect(res.variants.webp!.lossless).toBe(true);
    expect(res.variants.webp!.verified).toBe(true);
    expect(res.variants.webp!.bytes).toBeLessThan(res.outputBytes);

    const webpPixels = await sharp(res.variants.webp!.data)
      .ensureAlpha()
      .raw()
      .toBuffer();
    expect(webpPixels.equals(rawRgba)).toBe(true);

    if (res.variants.avif) {
      expect(res.variants.avif.lossless).toBe(true);
      expect(res.variants.avif.bytes).toBeLessThan(res.variants.webp!.bytes);
      const avifPixels = await sharp(res.variants.avif.data)
        .ensureAlpha()
        .raw()
        .toBuffer();
      expect(avifPixels.equals(rawRgba)).toBe(true);
    }
  }, 60_000);

  test('slimBuffer 支持 --lossy 有损模式（mozjpeg + palette PNG + 视觉无损 AVIF/WebP）', async () => {
    const jpeg = await makeBaselineJpegWithIccAndExif();
    const res = await slimBuffer(jpeg, { mode: 'lossy', variants: true });

    expect(res.format).toBe('jpeg');
    expect(res.lossless).toBe(false);
    expect(res.progressive).toBe(true);
    expect(res.outputBytes).toBeLessThan(res.rawBytes);
    expect(res.variants.avif).toBeDefined();
    expect(res.variants.avif!.lossless).toBe(false);
    expect(res.variants.avif!.bytes).toBeLessThan(res.outputBytes);
    if (res.variants.webp) {
      expect(res.variants.webp.lossless).toBe(false);
      expect(res.variants.webp.bytes).toBeLessThan(res.outputBytes);
    }

    const { png } = await makeNoisyRgbaPng();
    const pngLossy = await slimBuffer(png, { mode: 'lossy', variants: true });
    expect(pngLossy.format).toBe('png');
    expect(pngLossy.lossless).toBe(false);
    expect(pngLossy.outputBytes).toBeLessThan(pngLossy.rawBytes);
    expect(pngLossy.variants.avif?.lossless).toBe(false);
  }, 60_000);

  test('slim 批量处理目录（out 输出目录、dryRun、variants、跳过已有副文件）', async () => {
    const root = await mkdtemp(join(tmpdir(), 'slim-batch-'));
    try {
      const srcDir = join(root, 'src');
      const nestedDir = join(srcDir, 'nested');
      const outDir = join(root, 'out');
      await mkdir(nestedDir, { recursive: true });

      const { png } = await makeNoisyRgbaPng(128, 128);
      const jpeg = await makeBaselineJpegWithIccAndExif(128, 128);
      await writeFile(join(srcDir, 'ui.png'), png);
      await writeFile(join(nestedDir, 'photo.jpg'), jpeg);

      const preview = await slim(srcDir, {
        out: outDir,
        variants: true,
        verify: true,
        dryRun: true,
      });
      expect(preview.summary.scanned).toBe(2);
      expect(preview.summary.written).toBe(0);
      expect(preview.summary.dryRun).toBe(true);
      expect(await fileExists(outDir)).toBe(false);

      const applied = await slim(srcDir, {
        out: outDir,
        variants: true,
        verify: true,
      });
      expect(applied.summary.scanned).toBe(2);
      expect(applied.summary.written).toBe(2);
      expect(applied.summary.savedBytes).toBeGreaterThan(0);
      expect(await fileExists(join(outDir, 'ui.png'))).toBe(true);
      expect(await fileExists(join(outDir, 'ui.png.webp'))).toBe(true);
      expect(await fileExists(join(outDir, 'nested', 'photo.jpg'))).toBe(true);
      expect(await fileExists(join(outDir, 'nested', 'photo.jpg.avif'))).toBe(
        true,
      );

      // 再次扫描输出目录应自动跳过 .webp/.avif 副文件，仅统计 2 张主图
      const rescan = await slim(outDir, { dryRun: true });
      expect(rescan.summary.scanned).toBe(2);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }, 60_000);

  test('slimFile 单文件就地原子优化与参数校验错误', async () => {
    const root = await mkdtemp(join(tmpdir(), 'slim-file-'));
    try {
      const file = join(root, 'sample.jpg');
      const jpeg = await makeBaselineJpegWithIccAndExif(128, 128);
      await writeFile(file, jpeg);

      const res = await slimFile(file, { verify: true });
      expect(res.optimized).toBe(true);
      expect(res.written).toBe(true);
      expect(res.verified).toBe(true);
      const after = await readFile(file);
      expect(after.length).toBe(res.outputBytes);
      expect(await verifyPixelBitExact(jpeg, after, 'raw')).toBe(true);

      expect(() => normalizeSlimOptions({ jpegQuality: 101 })).toThrow(
        SlimError,
      );
      expect(() => normalizeSlimOptions({ concurrency: 0 })).toThrow(SlimError);
      try {
        await slim(join(root, 'missing.png'));
        expect.unreachable();
      } catch (error) {
        expect(isSlimError(error)).toBe(true);
        if (isSlimError(error)) {
          expect(error.code).toBe('NOT_FOUND');
        }
      }
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }, 60_000);
});

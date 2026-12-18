/**
 * 输入与输出安全/性能回归:
 * - .tape 普通文件与体积上限校验;
 * - --no-overwrite 提交期原子占位（消除规划-提交 TOCTOU）;
 * - 首帧 PNG 采样上限、前缀小窗解压与大图/解压炸弹防护。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  truncateSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { crc32 } from 'node:zlib';

import {
  MAX_FRAME_PIXELS,
  MAX_FRAME_PNG_BYTES,
  samplePngTopLeftRgb,
} from './backdrop-png.ts';
import { encodeRgbPng, isReelError, planReel, renderReel } from './index.ts';
import { MAX_TAPE_BYTES, commitStagedOutput } from './plan.ts';

function makeTmpDir(): string {
  return mkdtempSync(join(tmpdir(), 'reel-hardening-'));
}

function craftedPng(width: number, height: number): Buffer {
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

describe('.tape 输入护栏', () => {
  test('目录等非普通文件被拒为 INVALID_ARGUMENT', () => {
    const dir = makeTmpDir();
    try {
      const tapeDir = join(dir, 'fake.tape');
      mkdirSync(tapeDir);
      try {
        planReel({ tapeFile: tapeDir, cwd: dir, locale: 'en' });
        expect.unreachable();
      } catch (error) {
        expect(isReelError(error)).toBe(true);
        if (isReelError(error)) expect(error.code).toBe('INVALID_ARGUMENT');
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('超过体积上限的 .tape 在读取前被拒', () => {
    const dir = makeTmpDir();
    try {
      const tapeFile = join(dir, 'huge.tape');
      writeFileSync(tapeFile, '');
      truncateSync(tapeFile, MAX_TAPE_BYTES + 1);
      expect(MAX_TAPE_BYTES).toBeGreaterThan(0);
      try {
        planReel({ tapeFile, cwd: dir, locale: 'en' });
        expect.unreachable();
      } catch (error) {
        expect(isReelError(error)).toBe(true);
        if (isReelError(error)) expect(error.code).toBe('INVALID_ARGUMENT');
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('--no-overwrite 提交期原子保护', () => {
  test('commitStagedOutput 在目标已存在时拒绝覆盖并保留原内容', () => {
    const dir = makeTmpDir();
    try {
      const staged = join(dir, 'staged.mp4');
      const target = join(dir, 'out.mp4');
      writeFileSync(staged, 'NEW');
      writeFileSync(target, 'ORIGINAL');
      try {
        commitStagedOutput(staged, target, false, 'en');
        expect.unreachable();
      } catch (error) {
        expect(isReelError(error)).toBe(true);
        if (isReelError(error)) expect(error.code).toBe('OUTPUT_EXISTS');
      }
      expect(readFileSync(target, 'utf8')).toBe('ORIGINAL');
      expect(readFileSync(staged, 'utf8')).toBe('NEW');
      // 允许覆盖时正常替换
      commitStagedOutput(staged, target, true, 'en');
      expect(readFileSync(target, 'utf8')).toBe('NEW');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test.skipIf(process.platform === 'win32')(
    '规划后、提交前目标被并发创建 (含悬空软链): 仍原子拒绝覆盖',
    () => {
      const dir = makeTmpDir();
      try {
        const out = join(dir, 'race.mp4');
        const ctx = {
          resolveBin: (name: string) => `/fake/bin/${name}`,
          exec: (bin: string, args: readonly string[]) => {
            if (bin.endsWith('/vhs')) {
              const tape = readFileSync(args[0]!, 'utf8');
              const m = /Output "([^"]+)"/.exec(tape);
              const framesDir = m![1]!;
              mkdirSync(framesDir, { recursive: true });
              const rgb = new Uint8Array(4 * 4 * 3);
              for (let i = 0; i < rgb.length; i += 3) {
                rgb[i] = 0x16;
                rgb[i + 1] = 0x16;
                rgb[i + 2] = 0x1e;
              }
              writeFileSync(
                join(framesDir, 'frame-text-00001.png'),
                encodeRgbPng(4, 4, rgb),
              );
              // 模拟规划后提交前出现悬空软链 (existsSync 会误判为不存在)
              symlinkSync(join(dir, 'victim-target'), out);
              return { status: 0, stdout: '', stderr: '' };
            }
            if (bin.endsWith('/ffmpeg')) {
              const outArg = args[args.length - 1]!;
              writeFileSync(outArg, Buffer.from('FAKE'));
              return { status: 0, stdout: '', stderr: '' };
            }
            return {
              status: 0,
              stdout: JSON.stringify({
                streams: [
                  {
                    width: 1280,
                    height: 720,
                    r_frame_rate: '30/1',
                    codec_name: 'h264',
                    pix_fmt: 'yuv420p',
                  },
                ],
                format: { duration: '1.000' },
              }),
              stderr: '',
            };
          },
        };
        try {
          renderReel(
            {
              commands: ['echo ok'],
              outputs: [out],
              overwrite: false,
              resolution: '720p',
              fps: 30,
              cwd: dir,
              locale: 'en',
            },
            ctx,
          );
          expect.unreachable();
        } catch (error) {
          expect(isReelError(error)).toBe(true);
          if (isReelError(error)) expect(error.code).toBe('OUTPUT_EXISTS');
        }
        expect(existsSync(join(dir, 'victim-target'))).toBe(false);
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    },
    30_000,
  );

  test.skipIf(process.platform === 'win32')(
    'planReel 识别悬空软链输出已存在 (--no-overwrite)',
    () => {
      const dir = makeTmpDir();
      try {
        const out = join(dir, 'dangling.mp4');
        symlinkSync(join(dir, 'missing.mp4'), out);
        try {
          planReel({
            commands: ['echo ok'],
            outputs: [out],
            overwrite: false,
            cwd: dir,
            locale: 'en',
          });
          expect.unreachable();
        } catch (error) {
          expect(isReelError(error)).toBe(true);
          if (isReelError(error)) expect(error.code).toBe('OUTPUT_EXISTS');
        }
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    },
  );
});

describe('首帧 PNG 采样护栏与首行长图前缀解压', () => {
  test('大尺寸高压缩帧仅前缀解压仍精确回读左上角像素', () => {
    const dir = makeTmpDir();
    try {
      const width = 3000;
      const height = 120;
      const rgb = new Uint8Array(width * height * 3);
      for (let i = 0; i < rgb.length; i += 3) {
        rgb[i] = 0x22;
        rgb[i + 1] = 0x33;
        rgb[i + 2] = 0x44;
      }
      rgb[0] = 0x12;
      rgb[1] = 0x34;
      rgb[2] = 0x56;
      const file = join(dir, 'large-solid.png');
      writeFileSync(file, encodeRgbPng(width, height, rgb));
      expect(samplePngTopLeftRgb(file)).toEqual({
        r: 0x12,
        g: 0x34,
        b: 0x56,
      });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('超像素上限/超大文件/目录输入被拒返回 null 且不阻塞', () => {
    expect(MAX_FRAME_PIXELS).toBeLessThanOrEqual(64_000_000);
    expect(MAX_FRAME_PNG_BYTES).toBeLessThanOrEqual(32 * 1024 * 1024);
    const dir = makeTmpDir();
    try {
      const hugeHeader = join(dir, 'huge-header.png');
      writeFileSync(hugeHeader, craftedPng(10_000, 7_000));
      expect(samplePngTopLeftRgb(hugeHeader)).toBeNull();

      const hugeFile = join(dir, 'huge-body.png');
      writeFileSync(hugeFile, '');
      truncateSync(hugeFile, MAX_FRAME_PNG_BYTES + 1);
      expect(samplePngTopLeftRgb(hugeFile)).toBeNull();

      expect(samplePngTopLeftRgb(dir)).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

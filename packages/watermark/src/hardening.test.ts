/**
 * 评审回归: 恶意 / 畸形输入、写入语义 (权限 / 符号链接 / 取消) 与消息脱敏。
 */
import { afterAll, beforeAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { type Server, createServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { crc32 } from 'node:zlib';

import sharp from 'sharp';

import {
  RED,
  decodeRgba,
  near,
  pixelAt,
  solidPng,
  solidRgbPng,
} from '../test/helpers.ts';
import { decodeBmp, encodeBmp } from './bmp.ts';
import { isWatermarkError } from './errors.ts';
import { planPlacement } from './layout.ts';
import { MAX_INPUT_BYTES, MAX_INPUT_PIXELS, redactUrl } from './source.ts';
import { watermark, watermarkToBuffer } from './watermark.ts';
import { writeAtomically } from './write.ts';

const POSIX = process.platform !== 'win32';
const IS_ROOT = typeof process.getuid === 'function' && process.getuid() === 0;

let dir = '';
let markPath = '';
let paperPath = '';
let server: Server;
let base = '';

beforeAll(async () => {
  dir = mkdtempSync(join(tmpdir(), 'wm-hard-'));
  markPath = join(dir, 'mark.png');
  paperPath = join(dir, 'paper.png');
  writeFileSync(markPath, await solidPng(4, 4, RED));
  writeFileSync(
    paperPath,
    await solidRgbPng(20, 20, { r: 255, g: 255, b: 255 }),
  );
  server = createServer((req, res) => {
    if (req.url === '/huge-header.png') {
      res.statusCode = 200;
      res.setHeader('content-type', 'image/png');
      res.setHeader('content-length', String(MAX_INPUT_BYTES + 1));
      res.flushHeaders();
      return;
    }
    res.statusCode = 404;
    res.end('nope');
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

function bmpHeader(opts: {
  size: number;
  bpp: number;
  compression: number;
  colorsUsed?: number;
  width?: number;
  height?: number;
}): Uint8Array {
  const out = new Uint8Array(opts.size);
  const v = new DataView(out.buffer);
  out[0] = 0x42;
  out[1] = 0x4d;
  v.setUint32(2, opts.size, true);
  v.setUint32(10, 54, true);
  v.setUint32(14, 40, true);
  v.setInt32(18, opts.width ?? 1, true);
  v.setInt32(22, opts.height ?? 1, true);
  v.setUint16(26, 1, true);
  v.setUint16(28, opts.bpp, true);
  v.setUint32(30, opts.compression, true);
  v.setUint32(46, opts.colorsUsed ?? 0, true);
  return out;
}

/** 构造仅含合法 IHDR 的超大尺寸 PNG, 用于触发像素上限保护（无需真实像素载荷） */
function hugePngHeader(width: number, height: number): Uint8Array {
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

describe('畸形 BMP 只抛 WatermarkError', () => {
  test('位域掩码被截断 (文件长 54~65)', async () => {
    const bytes = bmpHeader({ size: 60, bpp: 32, compression: 3 });
    expect(() => decodeBmp(bytes)).toThrow(/截断|truncated/);
    expect(await codeOf(watermarkToBuffer(bytes, paperPath))).toBe(
      'DECODE_FAILED',
    );
  });

  test('调色板条目数 0xFFFFFFFF 不再触发分配失败', async () => {
    const bytes = bmpHeader({
      size: 80,
      bpp: 8,
      compression: 0,
      colorsUsed: 0xffffffff,
    });
    expect(
      await codeOf(Promise.resolve().then(() => decodeBmp(bytes))),
    ).not.toStartWith('NON_WM');
  });

  test('超大尺寸被拒 (像素预算 1e8)', () => {
    const bytes = bmpHeader({
      size: 54,
      bpp: 1,
      compression: 0,
      width: 16000,
      height: 16000,
    });
    expect(() => decodeBmp(bytes)).toThrow();
  });

  test('随机字节喂给解码器: 只允许 WatermarkError', () => {
    let s = 99;
    for (let n = 0; n < 300; n += 1) {
      const buf = new Uint8Array(54 + (n % 40));
      for (let i = 0; i < buf.length; i += 1) {
        s = (s * 1103515245 + 12345) % 2147483648;
        buf[i] = s % 256;
      }
      buf[0] = 0x42;
      buf[1] = 0x4d;
      try {
        decodeBmp(buf);
      } catch (error) {
        expect(isWatermarkError(error)).toBe(true);
      }
    }
  });
});

describe('合成与来源防护', () => {
  test('scale 超出 libvips 坐标上限 -> INVALID_ARGUMENT', async () => {
    expect(
      await codeOf(
        watermark(markPath, paperPath, {
          mark: { scale: 3e6 },
          output: { path: dir, filename: 'a.png' },
        }),
      ),
    ).toBe('INVALID_ARGUMENT');
    expect(
      await codeOf(
        watermark(markPath, paperPath, {
          mark: { scale: 1e7 },
          output: { path: dir, filename: 'a.png' },
        }),
      ),
    ).toBe('INVALID_ARGUMENT');
    expect(() =>
      planPlacement(
        { gap: 0, position: 'center', scale: 1e9 },
        { width: 10, height: 10 },
        { width: 4, height: 4 },
        'en',
      ),
    ).toThrow(/too large/);
  });

  test('非法 file: URL -> INVALID_ARGUMENT', async () => {
    for (const bad of [
      'file://evil/x.png',
      new URL('file://evil/x.png'),
      'file:///a%2Fb.png',
    ]) {
      expect(await codeOf(watermark(bad, paperPath))).toBe('INVALID_ARGUMENT');
    }
  });

  test.skipIf(!POSIX)('非普通文件 (FIFO) 被拒而非无限读取', async () => {
    const fifo = join(dir, 'fifo');
    expect(spawnSync('mkfifo', [fifo]).status).toBe(0);
    expect(await codeOf(watermark(fifo, paperPath))).toBe('INPUT_READ_FAILED');
  });

  test('allowRemote:false 拒绝 http(s) 来源', async () => {
    expect(
      await codeOf(
        watermark(`${base}/m.png`, paperPath, { allowRemote: false }),
      ),
    ).toBe('INVALID_ARGUMENT');
  });

  test('错误消息脱敏: 不回显凭据与查询串', async () => {
    const url = `http://user:pw@127.0.0.1:${new URL(base).port}/m.png?sig=SECRET#frag`;
    const msg = await watermark(url, paperPath).catch((e: Error) => e.message);
    expect(String(msg)).toContain('/m.png');
    expect(String(msg)).not.toContain('SECRET');
    expect(String(msg)).not.toContain('pw');
    expect(redactUrl('https://u:p@h.example/a/b.png?x=1#y')).toBe(
      'https://h.example/a/b.png',
    );
    expect(redactUrl('not a url')).toBe('<invalid url>');
  });

  test('输出文件名含路径分隔符/冒号/点目录被拒 (防逃出 output.path 与 Windows 盘符 ADS)', async () => {
    for (const name of [
      '../esc.png',
      'a/b.png',
      'a\\b.png',
      'C:evil.png',
      'evil.png:ads',
      '.',
      '..',
    ]) {
      expect(
        await codeOf(
          watermark(markPath, paperPath, {
            output: { path: join(dir, 'sub'), filename: name },
          }),
        ),
      ).toBe('INVALID_ARGUMENT');
    }
  });

  test('非法 fetchTimeoutMs 归为 WatermarkError(INVALID_ARGUMENT) 而非裸 RangeError', async () => {
    for (const badTimeout of [0, -1, Number.NaN, Number.POSITIVE_INFINITY]) {
      const code = await codeOf(
        watermark(`${base}/missing.png`, paperPath, {
          fetchTimeoutMs: badTimeout,
        }),
      );
      expect(code).toBe('INVALID_ARGUMENT');
    }
  });

  test('远程 Content-Length 超限: INPUT_TOO_LARGE 且取消响应体不阻挂', async () => {
    expect(MAX_INPUT_BYTES).toBeLessThanOrEqual(128 * 1024 * 1024);
    expect(await codeOf(watermark(`${base}/huge-header.png`, paperPath))).toBe(
      'INPUT_TOO_LARGE',
    );
  });

  test('超像素上限 PNG 在解码前被拒为 INPUT_TOO_LARGE', async () => {
    expect(MAX_INPUT_PIXELS).toBeLessThanOrEqual(64_000_000);
    const huge = hugePngHeader(10_000, 7_000);
    expect(await codeOf(watermarkToBuffer(markPath, huge))).toBe(
      'INPUT_TOO_LARGE',
    );
  });
});

describe('原子写入语义', () => {
  test.skipIf(!POSIX)('覆盖已有文件时继承权限位 (0600 不变 0644)', async () => {
    const target = join(dir, 'private.png');
    writeFileSync(target, 'old');
    chmodSync(target, 0o600);
    await watermark(markPath, paperPath, {
      output: { path: dir, filename: 'private.png' },
    });
    expect(statSync(target).mode % 0o1000).toBe(0o600);
  });

  test.skipIf(!POSIX)(
    '新建输出文件写入完成后权限为 0644 且不残留临时文件',
    async () => {
      const target = join(dir, 'fresh-mode.png');
      await watermark(markPath, paperPath, {
        output: { path: dir, filename: 'fresh-mode.png' },
      });
      expect(statSync(target).mode % 0o1000).toBe(0o644);
      expect(readdirSync(dir).filter((f) => f.endsWith('.wm.tmp'))).toEqual([]);
    },
  );

  test.skipIf(!POSIX)(
    '输出路径是符号链接: 写穿真实文件并保留链接',
    async () => {
      const real = join(dir, 'real.png');
      const link = join(dir, 'link.png');
      writeFileSync(real, 'old');
      symlinkSync(real, link);
      await watermark(markPath, paperPath, {
        gap: 0,
        mark: { position: 'top-left' },
        output: { path: dir, filename: 'link.png' },
      });
      expect(statSync(link).isFile()).toBe(true);
      const img = await decodeRgba(readFileSync(real));
      expect(near(pixelAt(img, 0, 0), RED, 0)).toBe(true);
      expect(readFileSync(link).equals(readFileSync(real))).toBe(true);
    },
  );

  test.skipIf(!POSIX || IS_ROOT)(
    '只读目录: WRITE_FAILED (而非 ENCODE_FAILED)',
    async () => {
      const ro = join(dir, 'ro');
      mkdirSync(ro);
      chmodSync(ro, 0o500);
      try {
        expect(
          await codeOf(
            watermark(markPath, paperPath, {
              output: { path: ro, filename: 'x.png' },
            }),
          ),
        ).toBe('WRITE_FAILED');
      } finally {
        chmodSync(ro, 0o700);
      }
    },
  );

  test('取消信号在落盘前生效: CANCELLED 且无文件 / 临时文件', async () => {
    const out = join(dir, 'cancel');
    const ac = new AbortController();
    ac.abort();
    expect(
      await codeOf(
        writeAtomically(
          join(out, 'x.png'),
          new Uint8Array([1]),
          'en',
          ac.signal,
        ),
      ),
    ).toBe('CANCELLED');
    expect(() => statSync(join(out, 'x.png'))).toThrow();
  });
});

describe('损坏输入归类与 BMP 不透明性', () => {
  test('截断的 PNG / JPEG 画布与水印 -> DECODE_FAILED (而非 ENCODE_FAILED)', async () => {
    const png = readFileSync(paperPath);
    const noise = Uint8Array.from(
      { length: 64 * 64 * 3 },
      (_, i) => (i * 2654435761) % 251,
    );
    const jpg = await sharp(noise, {
      raw: { width: 64, height: 64, channels: 3 },
    })
      .jpeg()
      .toBuffer();
    const bigPng = await sharp(noise, {
      raw: { width: 64, height: 64, channels: 3 },
    })
      .png()
      .toBuffer();
    for (const full of [bigPng, jpg]) {
      const cut = full.subarray(0, Math.floor(full.length / 2));
      const codes = [
        await codeOf(watermarkToBuffer(markPath, cut)),
        await codeOf(watermarkToBuffer(cut, png)),
      ];
      for (const code of codes)
        expect(['DECODE_FAILED', 'UNSUPPORTED_FORMAT', 'NO_ERROR']).toContain(
          code,
        );
      expect(codes).not.toContain('ENCODE_FAILED');
    }
  });

  test('不透明 BMP 画布: 输出 PNG 无 alpha, 输出 BMP 为 24 位', async () => {
    const data = new Uint8Array(10 * 10 * 3).fill(200);
    const bmp = encodeBmp({ data, width: 10, height: 10, channels: 3 });
    const png = await watermarkToBuffer(markPath, bmp, {
      output: { filename: 'x.png' },
    });
    expect((await sharp(png.data).metadata()).hasAlpha).toBe(false);
    const out = await watermarkToBuffer(markPath, bmp, {
      output: { filename: 'x.bmp' },
    });
    expect(out.data.byteLength).toBe(bmp.byteLength);
    expect(decodeBmp(bmp, 'en', { compact: true }).channels).toBe(3);
    expect(decodeBmp(bmp).channels).toBe(4);
  });
});

describe('进程被 process.exit 终止时清理临时文件', () => {
  test.skipIf(process.platform === 'win32')(
    '写入窗口内 process.exit -> 不残留 .wm.tmp',
    () => {
      const out = join(dir, 'exit-clean');
      const target = join(out, 'out.bin');
      const writeUrl = new URL('./write.ts', import.meta.url).href;
      // 借 rename 前的 signal.aborted 检查点在 .wm.tmp 落盘后确定性触发 process.exit,
      // 消除 400MB 分配与短定时器在 CI 并发下的竞态
      const script = `
        import { existsSync, readdirSync } from 'node:fs';
        import { writeAtomically } from ${JSON.stringify(writeUrl)};
        const out = ${JSON.stringify(out)};
        const signal = {
          get aborted() {
            if (
              existsSync(out) &&
              readdirSync(out).some((f) => f.endsWith('.wm.tmp'))
            ) {
              process.exit(143);
            }
            return false;
          },
        };
        await writeAtomically(${JSON.stringify(target)}, new Uint8Array(1024), 'en', signal);
      `;
      const res = spawnSync(process.execPath, ['-e', script], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      });
      expect(res.status).toBe(143);
      expect(readdirSync(out).filter((f) => f.endsWith('.wm.tmp'))).toEqual([]);
      expect(existsSync(target)).toBe(false);
    },
    60_000,
  );
});

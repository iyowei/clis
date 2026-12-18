/**
 * 双运行时冒烟：在真实 Node.js 子进程中加载构建产物 `dist/index.js`，
 * 验证纯 Node 环境（零 Bun 专有 API）下 PNG / JPEG 100% 数学无损压缩与像素逐比特校验全部可用。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const DIST_ENTRY = join(PKG_ROOT, 'dist', 'index.js');

const HAS_NODE =
  spawnSync('node', ['--version'], { stdio: 'ignore', timeout: 20_000 })
    .status === 0;

describe('slim 双运行时冒烟 (Node.js 加载 dist/index.js)', () => {
  test.skipIf(!HAS_NODE || !existsSync(DIST_ENTRY))(
    '纯 Node 进程执行 PNG 与 JPEG 无损压缩并验证像素逐比特一致',
    () => {
      const script = `
        import sharp from 'sharp';
        import * as api from ${JSON.stringify(pathToFileURL(DIST_ENTRY).href)};

        const w = 192, h = 192;
        const rgba = Buffer.alloc(w * h * 4);
        const rgb = Buffer.alloc(w * h * 3);
        let seed = 0x13579bdf;
        const nextByte = () => {
          seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
          return (seed >>> 24) & 0xff;
        };
        for (let y = 0; y < h; y++) {
          for (let x = 0; x < w; x++) {
            const i4 = (y * w + x) * 4;
            const i3 = (y * w + x) * 3;
            const r = Math.min(255, ((x * 220) / w) | (nextByte() & 0x1f));
            const g = Math.min(255, ((y * 220) / h) | (nextByte() & 0x1f));
            const b = Math.min(255, (((x + y) * 110) / w) | (nextByte() & 0x1f));
            rgba[i4] = r; rgba[i4 + 1] = g; rgba[i4 + 2] = b; rgba[i4 + 3] = y < 96 ? 255 : 180;
            rgb[i3] = r; rgb[i3 + 1] = g; rgb[i3 + 2] = b;
          }
        }
        const png = await sharp(rgba, { raw: { width: w, height: h, channels: 4 } }).png({ compressionLevel: 1 }).toBuffer();
        const jpg = await sharp(rgb, { raw: { width: w, height: h, channels: 3 } }).jpeg({ quality: 92, progressive: false }).toBuffer();

        const pngRes = await api.slimBuffer(png, { variants: true, verify: true });
        const jpgRes = await api.slimBuffer(jpg, { verify: true });

        let badCode = '';
        try {
          api.normalizeSlimOptions({ jpegQuality: 0 });
        } catch (e) {
          badCode = api.isSlimError(e) ? e.code : '';
        }

        process.stdout.write(JSON.stringify({
          exports: Object.keys(api).sort(),
          pngOptimized: pngRes.optimized,
          pngVerified: pngRes.verified,
          pngWebpLossless: pngRes.variants.webp?.lossless ?? false,
          jpgProgressive: jpgRes.progressive,
          jpgVerified: jpgRes.verified,
          badCode,
        }));
      `;
      const res = spawnSync('node', ['--input-type=module', '-e', script], {
        cwd: PKG_ROOT,
        encoding: 'utf8',
        timeout: 60_000,
      });
      expect(res.stderr).toBe('');
      expect(res.status).toBe(0);
      const out = JSON.parse(res.stdout) as {
        exports: string[];
        pngOptimized: boolean;
        pngVerified: boolean;
        pngWebpLossless: boolean;
        jpgProgressive: boolean;
        jpgVerified: boolean;
        badCode: string;
      };
      expect(out.exports).toEqual(
        expect.arrayContaining([
          'slim',
          'slimFile',
          'slimBuffer',
          'optimizeLosslessPng',
          'optimizeLosslessJpeg',
          'verifyPixelBitExact',
          'SlimError',
          'isSlimError',
        ]),
      );
      expect(out.pngOptimized).toBe(true);
      expect(out.pngVerified).toBe(true);
      expect(out.pngWebpLossless).toBe(true);
      expect(out.jpgProgressive).toBe(true);
      expect(out.jpgVerified).toBe(true);
      expect(out.badCode).toBe('INVALID_ARGUMENT');
    },
    90_000,
  );
});

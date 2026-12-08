/**
 * 双运行时冒烟: 在真实 Node.js 子进程中加载构建产物 `dist/index.js`, 对确定性像素夹具贴图并核对结果,
 * 证明发行产物在纯 Node 环境下 (无 Bun 专有 API) 可用且与 Bun 下像素一致。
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

describe('watermark 双运行时冒烟 (Node.js 加载 dist/index.js)', () => {
  test.skipIf(!HAS_NODE || !existsSync(DIST_ENTRY))(
    '纯 Node 进程贴图, 像素与预期一致',
    () => {
      const script = `
        import sharp from 'sharp';
        import * as api from ${JSON.stringify(pathToFileURL(DIST_ENTRY).href)};
        const mark = await sharp({ create: { width: 4, height: 4, channels: 4, background: '#ff0000' } }).png().toBuffer();
        const paper = await sharp({ create: { width: 16, height: 16, channels: 3, background: '#ffffff' } }).png().toBuffer();
        const res = await api.watermarkToBuffer(mark, paper, { gap: 2, mark: { position: 'top-left', opacity: 0.5 }, output: { filename: 'x.png' } });
        const raw = await sharp(res.data).ensureAlpha().raw().toBuffer();
        const at = (x, y) => Array.from(raw.slice((y * 16 + x) * 4, (y * 16 + x) * 4 + 4));
        let bmpOk = false;
        try { await api.watermarkToBuffer(mark, paper, { output: { filename: 'x.bmp' } }); bmpOk = true; } catch {}
        let code = '';
        try { await api.watermarkToBuffer(mark, paper, { mark: { scale: 0 } }); } catch (e) { code = e.code; }
        process.stdout.write(JSON.stringify({
          exports: Object.keys(api).sort(),
          placement: res.placement,
          inside: at(3, 3),
          outside: at(1, 1),
          bmpOk,
          code,
          isErr: api.isWatermarkError(new api.WatermarkError('INVALID_ARGUMENT', 'x')),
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
        placement: { x: number; y: number; visible: boolean };
        inside: number[];
        outside: number[];
        bmpOk: boolean;
        code: string;
        isErr: boolean;
      };
      expect(out.exports).toEqual(
        expect.arrayContaining([
          'watermark',
          'watermarkToBuffer',
          'WatermarkError',
          'normalizeOptions',
          'planPlacement',
        ]),
      );
      expect(out.placement).toMatchObject({ x: 2, y: 2, visible: true });
      expect(out.inside[0]).toBe(255);
      expect(Math.abs((out.inside[1] ?? 0) - 127.5)).toBeLessThanOrEqual(2);
      expect(out.inside[2]).toBe(out.inside[1]!);
      expect(out.outside).toEqual([255, 255, 255, 255]);
      expect(out.bmpOk).toBe(true);
      expect(out.code).toBe('INVALID_ARGUMENT');
      expect(out.isErr).toBe(true);
    },
    90_000,
  );
});

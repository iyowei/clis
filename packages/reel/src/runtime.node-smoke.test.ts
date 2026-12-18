/**
 * 双运行时冒烟: 在真实 Node.js 子进程中加载构建产物 `dist/index.js`,
 * 验证纯 Node 环境 (零 Bun 专有 API) 下布局计算、Tape 解析、背景 PNG 渲染与错误契约全部可用。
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

describe('reel 双运行时冒烟 (Node.js 加载 dist/index.js)', () => {
  test.skipIf(!HAS_NODE || !existsSync(DIST_ENTRY))(
    '纯 Node 进程执行布局、Tape 解析与背景 PNG 渲染',
    () => {
      const script = `
        import * as api from ${JSON.stringify(pathToFileURL(DIST_ENTRY).href)};

        const res = api.parseResolution('1080p');
        const layout = api.computeLayout({
          width: 640,
          height: 360,
          chrome: 'macos',
          shadow: true,
        });
        const tape = api.parseTapeContent('Type "echo hi"\\nEnter\\nSleep 500ms\\n');
        const png = api.renderBackdropPng({
          layout,
          backdropRgb: { r: 0x0f, g: 0x11, b: 0x1a },
          windowRgb: { r: 0x16, g: 0x16, b: 0x1e },
        });

        let badCode = '';
        try {
          api.validateCrf(99, 'en');
        } catch (err) {
          badCode = api.isReelError(err) ? err.code : '';
        }

        process.stdout.write(JSON.stringify({
          exports: Object.keys(api).sort(),
          resWidth: res.width,
          resHeight: res.height,
          winWidth: layout.winWidth,
          bodyLineCount: tape.bodyLines.length,
          pngBytes: png.length,
          pngMagic: png[0] === 0x89 && png[1] === 0x50 && png[2] === 0x4e && png[3] === 0x47,
          badCode,
        }));
      `;
      const result = spawnSync('node', ['--input-type=module', '-e', script], {
        cwd: PKG_ROOT,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      });
      expect(result.stderr).toBe('');
      expect(result.status).toBe(0);
      const out = JSON.parse(result.stdout) as {
        exports: string[];
        resWidth: number;
        resHeight: number;
        winWidth: number;
        bodyLineCount: number;
        pngBytes: number;
        pngMagic: boolean;
        badCode: string;
      };
      expect(out.exports).toEqual(
        expect.arrayContaining([
          'computeLayout',
          'diagnoseReel',
          'isReelError',
          'parseResolution',
          'parseTapeContent',
          'planReel',
          'ReelError',
          'renderBackdropPng',
          'renderReel',
        ]),
      );
      expect(out.resWidth).toBe(1920);
      expect(out.resHeight).toBe(1080);
      expect(out.winWidth).toBeGreaterThan(0);
      expect(out.bodyLineCount).toBe(3);
      expect(out.pngBytes).toBeGreaterThan(64);
      expect(out.pngMagic).toBe(true);
      expect(out.badCode).toBe('INVALID_ARGUMENT');
    },
    60_000,
  );
});

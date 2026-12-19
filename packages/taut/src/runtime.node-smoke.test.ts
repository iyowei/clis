/**
 * 双运行时冒烟: 在真实 Node.js 子进程中加载构建产物 `dist/index.js`,
 * 验证纯 Node 环境 (零 Bun 专有 API) 下技术栈识别、语言归一、产物解析与诊断入口全部可用。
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

describe('taut 双运行时冒烟 (Node.js 加载 dist/index.js)', () => {
  test.skipIf(!HAS_NODE || !existsSync(DIST_ENTRY))(
    '纯 Node 进程执行语言归一、技术栈探测与离线诊断',
    () => {
      const script = `
        import * as api from ${JSON.stringify(pathToFileURL(DIST_ENTRY).href)};

        const en = api.normalizeLocale('en');
        const zh = api.normalizeLocale('zh');
        const stacks = api.detectStacks(${JSON.stringify(PKG_ROOT)});
        const arch = api.parseLipoArch('Non-fat file: /tmp/demo is architecture: arm64');
        const badDylibs = api.parseOtoolNonSystemDylibs(
          '/tmp/demo:\\n\\t/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics\\n\\t/usr/lib/libSystem.B.dylib\\n\\t/opt/homebrew/lib/libfoo.dylib\\n',
        );
        const doctor = api.diagnoseTaut(${JSON.stringify(PKG_ROOT)}, {
          locale: 'en',
          exec: () => ({ ok: false, stdout: '', stderr: '', code: 127 }),
        });

        process.stdout.write(JSON.stringify({
          exports: Object.keys(api).sort(),
          en,
          zh,
          stacks,
          arch,
          badDylibs,
          doctorOk: doctor.ok,
          toolCount: doctor.tools.length,
          dims: api.ALL_DIMENSIONS,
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
        en: string;
        zh: string;
        stacks: string[];
        arch: { arch: string; isNonFat: boolean };
        badDylibs: string[];
        doctorOk: boolean;
        toolCount: number;
        dims: string[];
      };
      expect(out.exports).toEqual(
        expect.arrayContaining([
          'ALL_DIMENSIONS',
          'detectStacks',
          'diagnoseTaut',
          'normalizeLocale',
          'parseLipoArch',
          'parseOtoolNonSystemDylibs',
          'runArtifactProbe',
          'runCopyProbe',
          'runDeadProbe',
          'runTaut',
        ]),
      );
      expect(out.en).toBe('en');
      expect(out.zh).toBe('zh');
      expect(out.stacks).toContain('ts-node');
      expect(out.arch).toEqual({ arch: 'arm64', isNonFat: true });
      expect(out.badDylibs).toEqual(['/opt/homebrew/lib/libfoo.dylib']);
      expect(out.doctorOk).toBe(true);
      expect(out.toolCount).toBeGreaterThan(0);
      expect(out.dims).toEqual(['dead', 'copy', 'artifact', 'runtime']);
    },
    60_000,
  );
});

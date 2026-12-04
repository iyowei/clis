/**
 * `@iyowei/codd` 状态目录与 `.gitignore` 防 `symlink/..` 及悬空软链写入回归测试 (R2-B02)。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  symlinkSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { generateBundle } from './generate.ts';
import { assertSafeStateDir, joinRawUncollapsed } from './state-guard.ts';
import { prepareStateDir } from './state.ts';

describe('codd 状态目录软链守卫加固', () => {
  test('assertSafeStateDir 拦截经 symlink/.. 绕过祖先检查的路径', () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-dotdot-')));
    try {
      const aDir = join(base, 'a');
      const outside = join(base, 'outside', 'nested');
      mkdirSync(aDir, { recursive: true });
      mkdirSync(outside, { recursive: true });
      const linkPath = join(aDir, 'link');
      symlinkSync(
        outside,
        linkPath,
        process.platform === 'win32' ? 'junction' : 'dir',
      );
      expect(() => assertSafeStateDir(`${linkPath}/../state`, 'en')).toThrow(
        /symlink/i,
      );
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('prepareStateDir 遇到悬空 .gitignore 软链时硬拒绝且绝不穿透写入目标文件', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-dangling-')));
    try {
      const stateDir = join(base, '.codd-state');
      const victim = join(base, 'victim.txt');
      mkdirSync(stateDir, { recursive: true });
      symlinkSync(victim, join(stateDir, '.gitignore'));

      expect(() => prepareStateDir(stateDir, 'en')).toThrow(/symlink/i);
      expect(existsSync(victim)).toBe(false);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('single 模式显式配置 auth.keyFile 时正确写入 .env 的 MONGO_KEYFILE (R2-B11)', () => {
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-single-kf-')));
    try {
      const explicitKey = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/==';
      const outDir = join(base, 'out');
      const stateDir = join(base, '.codd-state');
      const res = generateBundle({
        manifest: {
          mode: 'single',
          name: 'demo-single',
          nodes: [
            { host: '127.0.0.1', os: 'linux', backupDir: '/tmp/backups' },
          ],
          auth: { keyFile: explicitKey },
          apps: [{ db: 'appdb', user: 'appuser' }],
        },
        outDir,
        stateDir,
      });
      const envText = readFileSync(join(res.bundleDirs[0]!, '.env'), 'utf8');
      expect(envText).toContain(`MONGO_KEYFILE=${explicitKey}`);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });

  test('R6-B05 / R7-B01 / R8-B02: Win32 跨盘锚定仅在 win32 生效, POSIX 保留 ./C: 为相对段不丢弃 workDir', () => {
    expect(joinRawUncollapsed('D:\\proj', '\\evil-link\\out', 'win32')).toBe(
      'D:\\evil-link\\out',
    );
    expect(joinRawUncollapsed('D:\\proj', '/evil-link/out', 'win32')).toBe(
      'D:/evil-link/out',
    );
    expect(joinRawUncollapsed('D:\\proj', '///evil-link/out', 'win32')).toBe(
      'D:///evil-link/out',
    );
    expect(
      joinRawUncollapsed('D:\\proj', '\\\\\\evil-link\\out', 'win32'),
    ).toBe('D:\\\\\\evil-link\\out');
    expect(joinRawUncollapsed('/work/proj', 'C:/link/out', 'darwin')).toBe(
      '/work/proj/C:/link/out',
    );
    expect(joinRawUncollapsed('/work/proj', 'C:/link/out', 'linux')).toBe(
      '/work/proj/C:/link/out',
    );
  });
});

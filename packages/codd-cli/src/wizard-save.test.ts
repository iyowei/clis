/**
 * 向导清单安全落盘守卫回归测试 (R8-B02):
 * - POSIX 上 `C:/...` 为普通相对路径, 必须挂接 `workDir` 并拦截 `workDir/C:` 符号链接穿越。
 */
import { describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { assertSafeManifestSavePath } from './wizard-save.ts';

describe('assertSafeManifestSavePath (R8-B02)', () => {
  test('POSIX 上拒绝经由 workDir/C: 符号链接的 C:/link/deploy.json 相对路径穿越', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-wiz-r8-')));
    try {
      const workDir = join(base, 'work');
      const victimDir = join(base, 'victim');
      mkdirSync(workDir, { recursive: true });
      mkdirSync(victimDir, { recursive: true });
      symlinkSync(victimDir, join(workDir, 'C:'));
      expect(() =>
        assertSafeManifestSavePath(workDir, 'C:/deploy.json'),
      ).toThrow(/符号链接|symlink/i);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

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
  writeFileSync,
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

  test('R16-B07: 相对 workDir 拦截 ../evil-link 软链逃逸, 且拒绝 existing.json/. 与尾斜杠绕过', () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(mkdtempSync(join(tmpdir(), 'codd-wiz-r16-')));
    const prevCwd = process.cwd();
    try {
      const sub = join(base, 'sub');
      const outside = join(base, 'outside');
      mkdirSync(sub, { recursive: true });
      mkdirSync(outside, { recursive: true });
      symlinkSync(outside, join(base, 'evil-link'));
      const existing = join(sub, 'existing.json');
      writeFileSync(existing, '{"keep":true}\n');

      process.chdir(sub);
      expect(() =>
        assertSafeManifestSavePath('.', '../evil-link/deploy.json'),
      ).toThrow(/符号链接|symlink/i);
      expect(() => assertSafeManifestSavePath(sub, 'existing.json/.')).toThrow(
        /路径段|separator/i,
      );
      expect(() => assertSafeManifestSavePath(sub, 'existing.json/')).toThrow(
        /路径段|separator/i,
      );
      // R17-B09: 拒绝空 saveFile 与 workDir 设备前缀
      expect(() => assertSafeManifestSavePath(sub, '')).toThrow(
        /不能为空|empty/i,
      );
      expect(() =>
        assertSafeManifestSavePath('\\\\?\\C:\\evil', 'deploy.json'),
      ).toThrow(/设备路径|device/i);
    } finally {
      process.chdir(prevCwd);
      rmSync(base, { recursive: true, force: true });
    }
  });
});

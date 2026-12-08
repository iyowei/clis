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
import {
  normalizeManifestFileNameInput,
  validateManifestFileName,
  validateManifestFileNameInput,
} from './wizard.ts';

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

describe('manifest filename auto-.json normalization & validation', () => {
  test('appends .json only when omitted while preserving strict CLI validation and rejecting unsafe stems', () => {
    expect(normalizeManifestFileNameInput('woz-mongodb-deploy')).toEqual({
      path: 'woz-mongodb-deploy.json',
      appendedJson: true,
    });
    expect(normalizeManifestFileNameInput('woz-mongodb-deploy.json')).toEqual({
      path: 'woz-mongodb-deploy.json',
      appendedJson: false,
    });
    expect(normalizeManifestFileNameInput('configs/prod')).toEqual({
      path: 'configs/prod.json',
      appendedJson: true,
    });
    expect(normalizeManifestFileNameInput('deploy.JSON')).toEqual({
      path: 'deploy.json',
      appendedJson: true,
    });

    expect(validateManifestFileNameInput('woz-mongodb-deploy')).toBeNull();
    expect(validateManifestFileNameInput('configs/prod')).toBeNull();
    expect(validateManifestFileNameInput('deploy.json')).toBeNull();
    expect(validateManifestFileNameInput('')).not.toBeNull();
    expect(validateManifestFileNameInput('configs/')).not.toBeNull();
    expect(validateManifestFileNameInput('woz.')).not.toBeNull();
    expect(validateManifestFileNameInput('.json')).not.toBeNull();
    expect(validateManifestFileNameInput('bad:name')).not.toBeNull();

    // Pre-bound CLI path validator remains strict
    expect(validateManifestFileName('woz-mongodb-deploy')).not.toBeNull();
    expect(validateManifestFileName('woz-mongodb-deploy.json')).toBeNull();
  });
});

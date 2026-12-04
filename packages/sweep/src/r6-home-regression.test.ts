/**
 * `@iyowei/sweep` 第 6 轮家目录跨端 fail-closed 与 Linux `home: null` 回收站回归测试 (R6-B04)。
 */
import { describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveConfigPath } from './config.ts';
import { safeOsHomedir } from './guard-device.ts';
import { createSweeper } from './sweep.ts';

describe('R6-B04: sweep Win32 家目录 fail-closed 与 Linux home: null 回收站回归', () => {
  test('safeOsHomedir 跳过 undefined 键, resolveConfigPath 在空 USERPROFILE / 显式空 homedir / 单边 HOMEDRIVE 下拒穿透', () => {
    expect(
      safeOsHomedir(
        { USERPROFILE: undefined, UserProfile: 'C:\\Users\\Alice' },
        'win32',
      ),
    ).toBe('C:\\Users\\Alice');

    expect(
      resolveConfigPath({
        platform: 'win32',
        env: { USERPROFILE: '', HOMEDRIVE: 'C:', HOMEPATH: '\\Users\\alice' },
      }).path,
    ).toBe('');
    expect(
      resolveConfigPath({
        platform: 'win32',
        homedir: '',
        env: { USERPROFILE: 'C:\\Users\\alice' },
      }).path,
    ).toBe('');
    expect(
      resolveConfigPath({
        platform: 'win32',
        env: { HOMEDRIVE: 'C:' },
      }).path,
    ).toBe('');
    // R9-B07: 保留原始未折叠 sym/.. 段供祖先软链守卫审查
    expect(
      resolveConfigPath({
        platform: 'linux',
        env: { HOME: '/tmp/sym/../escaped' },
      }).path,
    ).toBe('/tmp/sym/../escaped/.config/sweep/config.json');
    expect(
      resolveConfigPath({
        platform: 'linux',
        env: { XDG_CONFIG_HOME: '/tmp/sym/../escaped' },
      }).path,
    ).toBe('/tmp/sym/../escaped/sweep/config.json');
  });

  test('createSweeper({ home: null }) 不覆写 trashDeps.homedir, Linux 下可正常使用 env.HOME 回收站', async () => {
    if (process.platform === 'win32') return;
    const base = realpathSync(
      mkdtempSync(join(tmpdir(), 'sweep-r6-null-home-')),
    );
    try {
      const fakeHome = join(base, 'home');
      const root = join(base, 'work');
      const target = join(root, 'proj', 'target');
      mkdirSync(fakeHome, { recursive: true });
      mkdirSync(target, { recursive: true });
      writeFileSync(join(root, 'proj', 'Cargo.toml'), '[package]\nname="a"\n');
      writeFileSync(join(target, 'artifact.bin'), 'bytes');

      const sweeper = createSweeper({
        roots: [root],
        home: null,
        presets: { rust: { action: 'trash' } },
        trashDeps: {
          platform: 'linux',
          env: { HOME: fakeHome },
        },
      });
      const report = await sweeper.run();
      expect(report.removal?.trashed).toHaveLength(1);
      expect(report.removal?.failed).toHaveLength(0);
      expect(existsSync(target)).toBe(false);
    } finally {
      rmSync(base, { recursive: true, force: true });
    }
  });
});

import { describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { collectRawPathChain, resolveSafeDozeFilePath } from './config-path.ts';
import {
  removeDozeTarget,
  saveDozeConfig,
  upsertDozeTarget,
} from './config-write.ts';
import {
  loadDozeConfig,
  resolveDefaultDozeConfigPath,
  resolveDozeConfigPath,
  resolveTargetFromConfig,
  tryLoadDozeConfig,
  validateDozeConfig,
} from './config.ts';
import { isDozeError } from './errors.ts';

describe('@iyowei/doze 配置路径与安全读写', () => {
  test('按平台与环境变量解析默认配置路径 (覆盖 XDG / Windows / 空 HOME)', () => {
    expect(
      resolveDefaultDozeConfigPath({
        platform: 'linux',
        env: { XDG_CONFIG_HOME: '/opt/xdg' },
      }),
    ).toBe('/opt/xdg/doze/config.json');
    expect(
      resolveDefaultDozeConfigPath({
        platform: 'darwin',
        env: { HOME: '/Users/demo' },
      }),
    ).toBe('/Users/demo/.config/doze/config.json');
    expect(
      resolveDefaultDozeConfigPath({
        platform: 'darwin',
        env: { HOME: '' },
      }),
    ).toBe('');
    expect(
      resolveDefaultDozeConfigPath({
        platform: 'win32',
        env: { APPDATA: 'C:\\Users\\demo\\AppData\\Roaming' },
      }),
    ).toBe('C:\\Users\\demo\\AppData\\Roaming\\doze\\config.json');
    expect(
      resolveDefaultDozeConfigPath({
        platform: 'win32',
        env: { userprofile: 'D:\\Profiles\\demo' },
      }),
    ).toBe('D:\\Profiles\\demo\\AppData\\Roaming\\doze\\config.json');
    expect(
      resolveDozeConfigPath({
        configPath: '/custom/doze.json',
        env: { DOZE_CONFIG: '/env/doze.json' },
      }),
    ).toBe('/custom/doze.json');
    expect(
      resolveDozeConfigPath({
        env: { DOZE_CONFIG: '/env/doze.json' },
      }),
    ).toBe('/env/doze.json');
  });

  test('拒绝 Win32 盘符相对路径与设备命名空间路径', () => {
    expect(() =>
      resolveSafeDozeFilePath(
        'C:relative\\doze.json',
        'win32',
        'CONFIG_READ_FAILED',
      ),
    ).toThrow();
    expect(() =>
      resolveSafeDozeFilePath(
        '\\\\.\\pipe\\doze',
        'win32',
        'CONFIG_WRITE_FAILED',
      ),
    ).toThrow();
    expect(collectRawPathChain('/a/b/../c', 'linux')).toEqual([
      '/a',
      '/a/b',
      '/a/c',
    ]);
  });

  test('save / load / upsert / remove 全流程落盘且 POSIX 锁定 0o600', () => {
    const dir = mkdtempSync(join(tmpdir(), 'doze-cfg-test-'));
    try {
      const cfgPath = join(dir, 'nested', 'config.json');
      expect(tryLoadDozeConfig(cfgPath).exists).toBe(false);

      const saved = upsertDozeTarget(
        cfgPath,
        'win',
        { ssh: 'win-box', os: 'windows', delayMs: 2_000 },
        { setDefault: true },
      );
      expect(saved.defaultTarget).toBe('win');
      expect(saved.targets.win?.ssh).toBe('win-box');

      if (process.platform !== 'win32') {
        const mode = statSync(cfgPath).mode % 0o1000;
        expect(mode).toBe(0o600);
      }

      const loaded = loadDozeConfig(cfgPath);
      expect(loaded.config.targets.win?.os).toBe('windows');
      expect(resolveTargetFromConfig(loaded.config).name).toBe('win');

      expect(() =>
        upsertDozeTarget(
          cfgPath,
          'win',
          { ssh: 'win-other' },
          { overwrite: false },
        ),
      ).toThrow();

      upsertDozeTarget(
        cfgPath,
        'nas',
        { ssh: 'root@192.168.1.9', os: 'linux', hibernate: true },
        { setDefault: false },
      );
      const afterRemove = removeDozeTarget(cfgPath, 'win');
      expect(afterRemove.defaultTarget).toBe('nas');
      expect(Object.keys(afterRemove.targets)).toEqual(['nas']);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('validateDozeConfig 拦截损坏 schema 与未定义 defaultTarget', () => {
    expect(() => validateDozeConfig({ version: 2, targets: {} })).toThrow();
    expect(() =>
      validateDozeConfig({
        version: 1,
        defaultTarget: 'ghost',
        targets: { win: { ssh: 'win' } },
      }),
    ).toThrow();
    expect(() =>
      resolveTargetFromConfig({
        version: 1,
        defaultTarget: 'toString',
        targets: { win: { ssh: 'win' }, nas: { ssh: 'nas' } },
      }),
    ).toThrow();
    expect(() =>
      validateDozeConfig({
        version: 1,
        targets: { win: { ssh: '-oProxyCommand=id' } },
      }),
    ).toThrow();
  });

  test('拒绝通过符号链接读取或写入配置文件 (含 symlink/.. 逃逸)', () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'doze-cfg-test-'));
    try {
      const realDir = join(dir, 'real');
      const realFile = join(realDir, 'config.json');
      mkdirSync(realDir, { recursive: true });
      writeFileSync(
        realFile,
        JSON.stringify({ version: 1, targets: { win: { ssh: 'win' } } }),
      );
      const linkFile = join(dir, 'link.json');
      symlinkSync(realFile, linkFile);
      try {
        loadDozeConfig(linkFile, 'en');
        expect.unreachable();
      } catch (err) {
        expect(isDozeError(err)).toBe(true);
        if (isDozeError(err)) expect(err.code).toBe('CONFIG_READ_FAILED');
      }

      const linkDir = join(dir, 'linkdir');
      symlinkSync(realDir, linkDir);
      expect(() =>
        saveDozeConfig(`${linkDir}/../escape.json`, {
          version: 1,
          targets: {},
        }),
      ).toThrow();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

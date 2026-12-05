/**
 * `@iyowei/wake` 配置文件解析、安全读写与 ARP 解析单元测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  removeWakeTarget,
  saveWakeConfig,
  upsertWakeTarget,
} from './config-write.ts';
import {
  loadWakeConfig,
  resolveDefaultWakeConfigPath,
  resolveTargetFromConfig,
  resolveWakeConfigPath,
  tryLoadWakeConfig,
  validateWakeConfig,
} from './config.ts';
import { isWakeError } from './errors.ts';
import { parseArpTableOutput } from './network.ts';

const dirs: string[] = [];

function allocTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'wake-cfg-test-'));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop()!;
    rmSync(dir, { recursive: true, force: true });
  }
});

describe('wake 配置路径与校验加载', () => {
  test('按平台与环境变量优先级解析配置路径', () => {
    expect(
      resolveDefaultWakeConfigPath({
        platform: 'darwin',
        homedir: '/Users/demo',
        env: {},
      }),
    ).toBe('/Users/demo/.config/wake/config.json');

    expect(
      resolveDefaultWakeConfigPath({
        platform: 'win32',
        homedir: 'C:\\Users\\demo',
        env: { APPDATA: 'C:\\Users\\demo\\AppData\\Roaming' },
      }),
    ).toBe('C:\\Users\\demo\\AppData\\Roaming\\wake\\config.json');

    expect(
      resolveWakeConfigPath({
        configPath: '/custom/wake.json',
        env: { WAKE_CONFIG: '/env/wake.json' },
      }),
    ).toBe('/custom/wake.json');

    expect(
      resolveWakeConfigPath({
        env: { WAKE_CONFIG: '/env/wake.json' },
      }),
    ).toBe('/env/wake.json');

    expect(
      resolveDefaultWakeConfigPath({
        platform: 'linux',
        homedir: '/home/u',
        env: { XDG_CONFIG_HOME: 'relative/hijack' },
      }),
    ).toBe('/home/u/.config/wake/config.json');

    expect(
      resolveDefaultWakeConfigPath({
        platform: 'win32',
        homedir: 'C:\\Users\\fallback',
        env: { USERPROFILE: 'D:\\Users\\real' },
      }),
    ).toBe('D:\\Users\\real\\AppData\\Roaming\\wake\\config.json');

    // R6-B04: Win32 空 USERPROFILE 不穿透 HOMEDRIVE/HOMEPATH, 单边 HOMEDRIVE 不泄漏宿主机 HOME
    expect(
      resolveDefaultWakeConfigPath({
        platform: 'win32',
        env: { USERPROFILE: '', HOMEDRIVE: 'C:', HOMEPATH: '\\Users\\alice' },
      }),
    ).toBe('');
    expect(
      resolveDefaultWakeConfigPath({
        platform: 'win32',
        env: { HOMEDRIVE: 'C:' },
      }),
    ).toBe('');
    // R9-B07: 保留原始未折叠 sym/.. 段供祖先软链守卫审查
    expect(
      resolveDefaultWakeConfigPath({
        platform: 'linux',
        env: { HOME: '/tmp/sym/../escaped' },
      }),
    ).toBe('/tmp/sym/../escaped/.config/wake/config.json');
  });

  test('读写均拦截 symlink/.. 路径逃逸 (R2-B02)', () => {
    const base = realpathSync(allocTempDir());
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
    const attackCfg = `${linkPath}/../config.json`;
    expect(() =>
      saveWakeConfig(attackCfg, { version: 1, targets: {} }, { locale: 'en' }),
    ).toThrow(/symlink/i);
    expect(existsSync(join(base, 'outside', 'config.json'))).toBe(false);
    expect(() => loadWakeConfig(attackCfg, 'en')).toThrow(/symlink/i);
  });

  test('原子增删改查配置并维护 defaultTarget 与 0o600 权限', () => {
    const dir = allocTempDir();
    const cfgPath = join(dir, 'nested', 'config.json');

    expect(tryLoadWakeConfig(cfgPath)).toEqual({
      exists: false,
      path: cfgPath,
    });

    upsertWakeTarget(cfgPath, 'workstation', {
      macs: ['00-11-22-33-44-55', 'AA:BB:CC:DD:EE:FF'],
      host: '192.0.2.10',
      port: 22,
      relays: ['bastion-a'],
    });

    const loaded = loadWakeConfig(cfgPath);
    expect(loaded.config.defaultTarget).toBe('workstation');
    expect(loaded.config.targets.workstation?.macs).toEqual([
      '00:11:22:33:44:55',
      'aa:bb:cc:dd:ee:ff',
    ]);
    if (process.platform !== 'win32') {
      const mode = lstatSync(cfgPath).mode;
      expect(mode % 512).toBe(0o600);
    }

    const resolvedDefault = resolveTargetFromConfig(loaded.config);
    expect(resolvedDefault.name).toBe('workstation');

    upsertWakeTarget(
      cfgPath,
      'nas',
      { macs: ['02:00:00:00:00:01'], host: '192.0.2.20', port: 22 },
      { setDefault: true },
    );
    const updated = loadWakeConfig(cfgPath).config;
    expect(updated.defaultTarget).toBe('nas');
    expect(resolveTargetFromConfig(updated, 'workstation').name).toBe(
      'workstation',
    );

    const afterRemove = removeWakeTarget(cfgPath, 'nas');
    expect(afterRemove.defaultTarget).toBe('workstation');
    expect(Object.keys(afterRemove.targets)).toEqual(['workstation']);
  });

  test('拒绝损坏 JSON、符号链接目标与多目标无默认解析', () => {
    const dir = allocTempDir();
    const badPath = join(dir, 'bad.json');
    writeFileSync(badPath, '{not valid json', 'utf8');
    expect(() => loadWakeConfig(badPath)).toThrow();

    if (process.platform !== 'win32') {
      const realCfg = join(dir, 'real.json');
      const linkCfg = join(dir, 'link.json');
      saveWakeConfig(realCfg, {
        version: 1,
        targets: {
          a: { macs: ['00:11:22:33:44:55'] },
          b: { macs: ['00:11:22:33:44:66'] },
        },
      });
      symlinkSync(realCfg, linkCfg);
      try {
        loadWakeConfig(linkCfg);
        expect.unreachable();
      } catch (err) {
        expect(isWakeError(err)).toBe(true);
      }

      const two = loadWakeConfig(realCfg).config;
      expect(() => resolveTargetFromConfig(two)).toThrow();
    }
  });

  test('remoteWakeBin 校验与 relay-protocol 一致: 放行 ~/ 开头路径, 拒绝 ~user / 裸 ~/ / 中间 ~', () => {
    const valid = validateWakeConfig({
      version: 1,
      targets: {
        nas: {
          macs: ['00:11:22:33:44:55'],
          remoteWakeBin: '~/.bun/bin/wake',
        },
      },
    });
    expect(valid.targets.nas?.remoteWakeBin).toBe('~/.bun/bin/wake');

    for (const bad of ['~root/wake', '~/', '/opt/~/wake', '-oEvil', '../x']) {
      expect(() =>
        validateWakeConfig({
          version: 1,
          targets: {
            nas: { macs: ['00:11:22:33:44:55'], remoteWakeBin: bad },
          },
        }),
      ).toThrow(/remoteWakeBin/);
    }
  });
});

describe('跨平台 ARP 邻接表解析', () => {
  test('同时兼容 Linux ip neigh、macOS arp -an 与 Windows arp -a 并过滤组播 MAC', () => {
    const sample = [
      '192.0.2.10 dev eth0 lladdr 00:11:22:33:44:55 REACHABLE',
      '? (192.0.2.20) at aa-bb-cc-dd-ee-ff on en0 ifscope [ethernet]',
      '  192.0.2.30           02-00-5e-00-01-02     dynamic',
      '224.0.0.22 dev eth0 lladdr 01:00:5e:00:00:16 PERMANENT',
      '? (192.0.2.99) at (incomplete) on en0 ifscope [ethernet]',
    ].join('\n');

    expect(parseArpTableOutput(sample)).toEqual([
      {
        ip: '192.0.2.10',
        mac: '00:11:22:33:44:55',
        iface: 'eth0',
        state: 'REACHABLE',
      },
      {
        ip: '192.0.2.20',
        mac: 'aa:bb:cc:dd:ee:ff',
        iface: 'en0',
      },
      {
        ip: '192.0.2.30',
        mac: '02:00:5e:00:01:02',
        state: 'dynamic',
      },
    ]);
  });
});

describe('R12-B06: nonexistent/../victim 配置写入防绕过', () => {
  test('saveWakeConfig 与 upsertWakeTarget 折叠检查真实落点且绝不建垃圾目录', () => {
    const base = realpathSync(allocTempDir());
    const ghostDir = join(base, 'nonexistent');
    const existingCfg = join(base, 'existing.json');
    upsertWakeTarget(existingCfg, 'win', {
      macs: ['00:11:22:33:44:55'],
      host: '192.0.2.1',
    });
    const dotdotExisting = `${ghostDir}/../existing.json`;
    // R13-B06: 读侧 tryLoadWakeConfig 与写侧统一折叠, 使交互式 wake init 能发现既有目标并询问覆盖
    const probeLoaded = tryLoadWakeConfig(dotdotExisting, 'en');
    expect(probeLoaded.exists).toBe(true);
    expect(() =>
      saveWakeConfig(
        `${ghostDir}/.`,
        { version: 1, targets: {} },
        { locale: 'en' },
      ),
    ).toThrow(/dot-segment|directory/i);
    expect(() =>
      saveWakeConfig(
        `${ghostDir}/sub/..`,
        { version: 1, targets: {} },
        { locale: 'en' },
      ),
    ).toThrow(/dot-segment|directory/i);
    expect(() =>
      upsertWakeTarget(
        dotdotExisting,
        'win',
        { macs: ['aa:bb:cc:dd:ee:ff'] },
        { overwrite: false, locale: 'en' },
      ),
    ).toThrow(/already exists/i);
    expect(existsSync(ghostDir)).toBe(false);
    expect(loadWakeConfig(existingCfg).config.targets.win?.macs).toEqual([
      '00:11:22:33:44:55',
    ]);

    if (process.platform !== 'win32') {
      const targetFile = join(base, 'secret.txt');
      const linkCfg = join(base, 'victim.json');
      writeFileSync(targetFile, 'KEEP_ME', 'utf8');
      symlinkSync(targetFile, linkCfg);
      expect(() =>
        saveWakeConfig(
          `${ghostDir}/../victim.json`,
          { version: 1, targets: {} },
          { locale: 'en' },
        ),
      ).toThrow(/symlink/i);
      expect(existsSync(ghostDir)).toBe(false);
      expect(lstatSync(linkCfg).isSymbolicLink()).toBe(true);
    }
  });
});

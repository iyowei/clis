/**
 * `@iyowei/fan` 持久化状态读写、原生 LaunchDaemon 辅助与特权路径环境变量防绕过测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  FAN_DAEMON_LABEL,
  buildLaunchDaemonPlist,
  ensurePersistDaemon,
  getPersistDaemonStatus,
  installPersistDaemon,
  uninstallPersistDaemon,
} from './daemon.ts';
import { isFanError } from './errors.ts';
import {
  createMacOsFanStateStore,
  mergePersistedState,
  readPersistedState,
} from './state.ts';

function withTempDir(fn: (dir: string) => void): void {
  const dir = mkdtempSync(join(tmpdir(), 'fan-state-test-'));
  try {
    fn(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

describe('@iyowei/fan 持久化状态读写与合并', () => {
  test('readPersistedState 与 mergePersistedState 覆盖读写与合并', () => {
    withTempDir((dir) => {
      const statePath = join(dir, 'state.json');
      expect(readPersistedState(statePath)).toBeNull();

      const first = mergePersistedState(
        null,
        {
          '0': { mode: 'manual', kind: 'percent', value: 30 },
          '1': { mode: 'manual', kind: 'percent', value: 30 },
        },
        '2026-11-25T00:00:00.000Z',
      );
      const store = createMacOsFanStateStore({ statePath });
      store.write(first);

      const loaded = readPersistedState(statePath);
      expect(loaded).toEqual(first);

      const merged = mergePersistedState(
        loaded,
        { '0': { mode: 'auto' } },
        '2026-11-25T00:01:00.000Z',
      );
      expect(merged.fans).toEqual({
        '0': { mode: 'auto' },
        '1': { mode: 'manual', kind: 'percent', value: 30 },
      });
    });
  });

  test('readPersistedState 拒绝符号链接与损坏 JSON', () => {
    withTempDir((dir) => {
      const real = join(dir, 'real.json');
      const link = join(dir, 'link.json');
      writeFileSync(real, '{"version":1,"updatedAt":"","fans":{}}', 'utf8');
      symlinkSync(real, link);

      const badFiles: Array<[string, string, string | null]> = [
        ['symlink', link, null],
        ['bad-json', join(dir, 'bad.json'), '{broken-json'],
        ['bad-ver', join(dir, 'bad-ver.json'), '{"version":99,"fans":{}}'],
        [
          'bad-range',
          join(dir, 'bad-range.json'),
          JSON.stringify({
            version: 1,
            updatedAt: '',
            fans: { '0': { mode: 'manual', kind: 'percent', value: 150 } },
          }),
        ],
        [
          'bad-rpm',
          join(dir, 'bad-rpm.json'),
          JSON.stringify({
            version: 1,
            updatedAt: '',
            fans: { '0': { mode: 'manual', kind: 'rpm', value: 0 } },
          }),
        ],
        [
          'bad-strategy',
          join(dir, 'bad-strategy.json'),
          JSON.stringify({
            version: 1,
            updatedAt: '',
            fans: {
              '0': {
                mode: 'manual',
                kind: 'rpm',
                value: 3000,
                strategy: 'invalid',
              },
            },
          }),
        ],
      ];

      for (const [label, target, body] of badFiles) {
        if (body !== null) writeFileSync(target, body, 'utf8');
        try {
          readPersistedState(target);
          throw new Error(`Expected STATE_CORRUPT for ${label}`);
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) expect(err.code).toBe('STATE_CORRUPT');
        }
      }
    });
  });

  test('createMacOsFanStateStore 支持可写嵌套新目录免 sudo 直写与空 FAN_STATE_PATH 回退', () => {
    withTempDir((dir) => {
      const nestedState = join(dir, 'nested', 'sub', 'state.json');
      const store = createMacOsFanStateStore({
        statePath: nestedState,
        platform: 'darwin',
        geteuid: () => 501,
        sudoBin: join(dir, 'missing-sudo-must-not-run'),
      });
      const sample = mergePersistedState(
        null,
        { '0': { mode: 'manual', kind: 'percent', value: 40 } },
        '2026-11-26T00:00:00.000Z',
      );
      store.write(sample);
      expect(readPersistedState(nestedState)).toEqual(sample);

      const defaultPathStore = createMacOsFanStateStore({
        env: { FAN_STATE_PATH: '   ' },
      });
      expect(defaultPathStore.path).toContain('iyowei-fan');
    });
  });
});

describe('@iyowei/fan LaunchDaemon plist 与平台守卫', () => {
  test('buildLaunchDaemonPlist 直接启动原生 fan-helper daemon, 零 python3', () => {
    const plist = buildLaunchDaemonPlist({
      label: FAN_DAEMON_LABEL,
      daemonScriptPath: '/Library/Application Support/iyowei-fan/fan-helper',
      statePath: '/Library/Application Support/iyowei-fan/state.json',
      socketPath: '/Library/Application Support/iyowei-fan/fan.sock',
      logPath: '/var/log/iyowei-fan.log',
    });
    expect(plist).toContain(`<string>${FAN_DAEMON_LABEL}</string>`);
    expect(plist).toContain(
      '<string>/Library/Application Support/iyowei-fan/fan-helper</string>',
    );
    expect(plist).toContain('<string>daemon</string>');
    expect(plist).toContain('<string>--state</string>');
    expect(plist).toContain('<string>--socket</string>');
    expect(plist).not.toContain('python3');
    expect(plist).toContain('<key>RunAtLoad</key>');
    expect(plist).toContain('<key>KeepAlive</key>');
  });

  test('ensurePersistDaemon 在二进制与 plist 逐字节一致时免 sudo 短路返回 unchanged', () => {
    if (process.platform === 'win32') return;
    withTempDir((dir) => {
      const plistPath = join(dir, 'com.iyowei.fan.plist');
      const daemonScriptPath = join(dir, 'fan-helper');
      const statePath = join(dir, 'state.json');
      const socketPath = join(dir, 'fan.sock');
      const logPath = join(dir, 'iyowei-fan.log');
      const fakeHelper = join(dir, 'packaged-fan-helper');
      const fakeLaunchctl = join(dir, 'fake-launchctl');

      writeFileSync(fakeHelper, 'UNIVERSAL_HELPER_BYTES_V1', 'utf8');
      chmodSync(fakeHelper, 0o755);
      copyFileSync(fakeHelper, daemonScriptPath);
      writeFileSync(fakeLaunchctl, '#!/bin/sh\nexit 0\n', 'utf8');
      chmodSync(fakeLaunchctl, 0o755);

      writeFileSync(
        plistPath,
        buildLaunchDaemonPlist({
          label: FAN_DAEMON_LABEL,
          daemonScriptPath,
          statePath,
          socketPath,
          logPath,
        }),
        'utf8',
      );

      const sync = ensurePersistDaemon({
        platform: 'darwin',
        plistPath,
        daemonScriptPath,
        statePath,
        socketPath,
        logPath,
        helperBin: fakeHelper,
        launchctlBin: fakeLaunchctl,
        sudoBin: join(dir, 'missing-sudo-must-not-be-called'),
        probeIpc: () => true,
      });
      expect(sync.action).toBe('unchanged');
      expect(sync.status.installed).toBe(true);
      expect(sync.status.running).toBe(true);
    });
  });

  test('getPersistDaemonStatus 与非 darwin / 缺 helper 平台守卫', () => {
    withTempDir((dir) => {
      const plistPath = join(dir, 'com.iyowei.fan.plist');
      const daemonScriptPath = join(dir, 'fan-helper');
      const statePath = join(dir, 'state.json');

      const missing = getPersistDaemonStatus({
        plistPath,
        daemonScriptPath,
        statePath,
        launchctlBin: join(dir, 'no-launchctl'),
      });
      expect(missing.installed).toBe(false);
      expect(missing.running).toBe(false);
      expect(missing.state).toBeNull();

      writeFileSync(plistPath, '<plist/>', 'utf8');
      writeFileSync(daemonScriptPath, 'bin', 'utf8');
      writeFileSync(
        statePath,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-11-25T00:00:00.000Z',
          fans: { '0': { mode: 'manual', kind: 'percent', value: 30 } },
        }),
        'utf8',
      );
      const present = getPersistDaemonStatus({
        plistPath,
        daemonScriptPath,
        statePath,
        launchctlBin: join(dir, 'no-launchctl'),
      });
      expect(present.installed).toBe(true);
      expect(present.running).toBe(false);
      expect(present.state?.fans['0']).toEqual({
        mode: 'manual',
        kind: 'percent',
        value: 30,
      });

      for (const fn of [
        () =>
          installPersistDaemon({
            platform: 'linux',
            plistPath,
            daemonScriptPath,
          }),
        () =>
          uninstallPersistDaemon({
            platform: 'linux',
            plistPath,
            daemonScriptPath,
          }),
      ]) {
        try {
          fn();
          throw new Error('Expected UNSUPPORTED_PLATFORM');
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) expect(err.code).toBe('UNSUPPORTED_PLATFORM');
        }
      }

      writeFileSync(statePath, '{broken', 'utf8');
      const corruptStatus = getPersistDaemonStatus({
        plistPath,
        daemonScriptPath,
        statePath,
        launchctlBin: join(dir, 'no-launchctl'),
      });
      expect(corruptStatus.state).toBeNull();
      expect(corruptStatus.stateError).toContain('损坏');

      try {
        uninstallPersistDaemon({
          platform: 'darwin',
          helperBin: join(dir, 'missing-fan-helper'),
          plistPath,
          daemonScriptPath,
        });
        throw new Error('Expected SMC_UNAVAILABLE');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('SMC_UNAVAILABLE');
          expect(err.details?.reason).toBe('missing_helper');
        }
      }
    });
  });
});

describe('@iyowei/fan 特权路径环境变量防绕过', () => {
  test('特权写入与守护安装/卸载拒绝通过 FAN_STATE_PATH / FAN_SOCKET_PATH 覆写路径', () => {
    const sample = mergePersistedState(
      null,
      { '0': { mode: 'manual', kind: 'percent', value: 40 } },
      '2026-12-02T00:00:00.000Z',
    );
    let spawned = false;
    const store = createMacOsFanStateStore({
      platform: 'darwin',
      env: { FAN_STATE_PATH: '/etc/evil-target' },
      geteuid: () => 501,
      exists: () => false,
      spawnSyncFn: (() => {
        spawned = true;
        throw new Error('must not invoke sudo');
      }) as never,
    });
    try {
      store.write(sample);
      throw new Error('Expected PERMISSION_DENIED for FAN_STATE_PATH override');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) {
        expect(err.code).toBe('PERMISSION_DENIED');
        expect(err.details?.reason).toBe('untrusted_env_path');
      }
    }
    expect(spawned).toBe(false);

    for (const run of [
      () =>
        installPersistDaemon({
          platform: 'darwin',
          env: { FAN_STATE_PATH: '/etc/evil-state' },
          exists: () => true,
          spawnSyncFn: (() => {
            spawned = true;
            throw new Error('must not invoke sudo');
          }) as never,
        }),
      () =>
        uninstallPersistDaemon({
          platform: 'darwin',
          purgeState: true,
          env: { FAN_STATE_PATH: '/etc/evil-state' },
          exists: () => true,
          spawnSyncFn: (() => {
            spawned = true;
            throw new Error('must not invoke sudo');
          }) as never,
        }),
      () =>
        installPersistDaemon({
          platform: 'darwin',
          env: { FAN_SOCKET_PATH: '/tmp/evil.sock' },
          exists: () => true,
          spawnSyncFn: (() => {
            spawned = true;
            throw new Error('must not invoke sudo');
          }) as never,
        }),
    ]) {
      try {
        run();
        throw new Error('Expected PERMISSION_DENIED');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
          expect(err.details?.reason).toBe('untrusted_env_path');
        }
      }
    }
    expect(spawned).toBe(false);
  });

  test('readPersistedState 与 write 均拒绝上层祖先目录符号链接', () => {
    const dir = mkdtempSync(join(tmpdir(), 'fan-state-anc-'));
    try {
      const realRoot = join(dir, 'real-root');
      const linkRoot = join(dir, 'link-root');
      const nested = join(realRoot, 'nested');
      chmodSync(dir, 0o755);
      mkdirSync(nested, { recursive: true });
      symlinkSync(realRoot, linkRoot);
      const target = join(linkRoot, 'nested', 'state.json');
      writeFileSync(
        join(nested, 'state.json'),
        '{"version":1,"updatedAt":"","fans":{}}',
        'utf8',
      );
      expect(() => readPersistedState(target)).toThrow(/祖先目录|符号链接/);
      const store = createMacOsFanStateStore({ statePath: target });
      expect(() =>
        store.write({
          version: 1,
          updatedAt: '2026-12-03T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        }),
      ).toThrow(/祖先目录|符号链接/);
      // R8-B05: macOS/POSIX 含反斜杠目录名软链 (dir\link) 与叶节点 /tmp 不得绕过守卫
      if (process.platform !== 'win32') {
        const bsLink = join(dir, 'dir\\link');
        symlinkSync(realRoot, bsLink);
        expect(() => readPersistedState(join(bsLink, 'state.json'))).toThrow(
          /祖先目录|符号链接/,
        );
      }
      if (process.platform === 'darwin') {
        expect(() => readPersistedState('/tmp')).toThrow(/符号链接/);
      }
      // R9-B02: ensurePersistDaemon 遇到环境变量 FAN_STATE_PATH 须先于 onBeforeElevate 拒行
      let prompted = false;
      expect(() =>
        ensurePersistDaemon({
          platform: 'darwin',
          helperBin: join(dir, 'fake-helper'),
          exists: (p) => p === join(dir, 'fake-helper'),
          env: { FAN_STATE_PATH: '/private/tmp/evil-fan/state.json' },
          geteuid: () => 501,
          onBeforeElevate: () => {
            prompted = true;
          },
          spawnSyncFn: () => {
            throw new Error('must not spawn sudo');
          },
        }),
      ).toThrow(/FAN_STATE_PATH/);
      expect(prompted).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

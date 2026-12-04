/**
 * 原生 C `daemon.c` 电源状态机、保底下限温控闭环与旧版 `fan-daemon.py` 无损升级迁移测试:
 * - 覆盖 USB-C 唤醒升格 FullWake、真 DarkWake、DarkWake->FullWake 升格、亮屏空闲息屏、外接屏/内置合盖与 SIGTERM 释放;
 * - 覆盖保底下限 (floor) 高温平滑提速、降温死守下限、忽略 Tf06 常量、--once 避让与 --fixed 零轮询;
 * - 覆盖从旧版 Python `fan-daemon.py` 自动升级迁移至原生 `fan-helper` 及沙箱安装/卸载实测。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  FAN_DAEMON_LABEL,
  buildLaunchDaemonPlist,
  ensurePersistDaemon,
  getPersistDaemonStatus,
} from './daemon.ts';
import { resolveNativeTestHarness } from './ipc.fixtures.ts';
import { resolveNativeHelperPath } from './native-helper.ts';

const NATIVE_HARNESS = resolveNativeTestHarness();
const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 30_000);

function makeTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'fan-daemon-test-'));
  tempDirs.push(dir);
  return dir;
}

describe('原生 fan-helper daemon 电源状态机与温控闭环回归仿真', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '精确区分 USB-C 升格 FullWake、真 DarkWake、升格恢复、空闲息屏、合盖模式与 SIGTERM 释放',
    () => {
      const dir = makeTempDir();
      const statePath = join(dir, 'state.json');
      writeFileSync(
        statePath,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-11-27T02:46:45.000Z',
          fans: {
            '0': { mode: 'manual', kind: 'percent', value: 100 },
            '1': { mode: 'manual', kind: 'percent', value: 100 },
          },
        }),
        'utf8',
      );

      const res = spawnSync(
        NATIVE_HARNESS!,
        ['power-state-machine', statePath],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      const failDetail = [res.error?.message, res.stderr]
        .filter(Boolean)
        .join('\n');
      expect(res.status, failDetail).toBe(0);
      expect(res.stdout.trim().split('\n').at(-1)).toBe(
        'DAEMON_STATE_MACHINE_OK',
      );
    },
    25_000,
  );

  test.skipIf(NATIVE_HARNESS === null)(
    '保底下限 (floor) 闭环随核心温度升高平滑提速、降温回落死守下限, 忽略 Tf* 常量并尊重 --fixed 与 --once',
    () => {
      const dir = makeTempDir();
      const statePath = join(dir, 'floor-state.json');
      writeFileSync(
        statePath,
        JSON.stringify({
          version: 1,
          updatedAt: '2026-11-27T03:20:00.000Z',
          fans: {
            '0': {
              mode: 'manual',
              kind: 'rpm',
              value: 3000,
              strategy: 'floor',
            },
            '1': {
              mode: 'manual',
              kind: 'rpm',
              value: 3000,
              strategy: 'floor',
            },
          },
        }),
        'utf8',
      );

      const res = spawnSync(NATIVE_HARNESS!, ['thermal-floor', statePath], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      const failDetail = [res.error?.message, res.stderr]
        .filter(Boolean)
        .join('\n');
      expect(res.status, failDetail).toBe(0);
      expect(res.stdout.trim().split('\n').at(-1)).toBe(
        'THERMAL_FLOOR_LOOP_OK',
      );
    },
    25_000,
  );
});

describe('旧版 Python fan-daemon.py 无损迁移与原生安装/卸载沙箱', () => {
  test('从旧版 Python fan-daemon.py 升级时自动识别 installed 并触发 updated 迁移', () => {
    const dir = makeTempDir();
    const plistPath = join(dir, 'com.iyowei.fan.plist');
    const daemonScriptPath = join(dir, 'fan-helper');
    const legacyPyPath = join(dir, 'fan-daemon.py');
    const statePath = join(dir, 'state.json');
    const socketPath = join(dir, 'fan.sock');
    const logPath = join(dir, 'iyowei-fan.log');
    const fakeHelper = join(dir, 'packaged-fan-helper');

    writeFileSync(fakeHelper, 'NATIVE_HELPER_V1', 'utf8');
    writeFileSync(legacyPyPath, '#!/usr/bin/python3\n', 'utf8');
    writeFileSync(
      plistPath,
      '<plist><string>/usr/bin/python3</string><string>fan-daemon.py</string></plist>',
      'utf8',
    );

    const before = getPersistDaemonStatus({
      platform: 'darwin',
      plistPath,
      daemonScriptPath,
      statePath,
      socketPath,
      logPath,
      helperBin: fakeHelper,
      launchctlBin: join(dir, 'no-launchctl'),
    });
    expect(before.installed).toBe(true);

    const calls: Array<{ cmd: string; args: string[] }> = [];
    const res = ensurePersistDaemon({
      platform: 'darwin',
      plistPath,
      daemonScriptPath,
      statePath,
      socketPath,
      logPath,
      helperBin: fakeHelper,
      geteuid: () => 0,
      launchctlBin: '/bin/launchctl',
      probeIpc: () => false,
      spawnSyncFn: ((cmd: string, args: string[]) => {
        calls.push({ cmd, args: [...args] });
        return {
          pid: 1,
          output: ['', '', ''],
          stdout: '',
          stderr: '',
          status: 0,
          signal: null,
        };
      }) as never,
    });
    expect(res.action).toBe('updated');
    expect(res.migratedFromLegacy).toBe(true);
    const installCall = calls.find((c) => c.args[0] === 'install-daemon');
    expect(installCall?.cmd).toBe(fakeHelper);
    expect(installCall?.args[1]).toBe(plistPath);
    expect(installCall?.args[3]).toBe(daemonScriptPath);

    // 非 root 迁移前应触发一次 onBeforeElevate('migrate-legacy')
    const fakeSudo = join(dir, 'fake-sudo');
    writeFileSync(fakeSudo, '#!/bin/sh\n', 'utf8');
    const reasons: string[] = [];
    ensurePersistDaemon({
      platform: 'darwin',
      helperBin: fakeHelper,
      daemonScriptPath,
      plistPath,
      statePath,
      socketPath,
      geteuid: () => 501,
      sudoBin: fakeSudo,
      launchctlBin: '/bin/launchctl',
      probeIpc: () => false,
      onBeforeElevate: (r) => reasons.push(r),
      spawnSyncFn: (() => ({
        pid: 1,
        output: ['', '', ''],
        stdout: '',
        stderr: '',
        status: 0,
        signal: null,
      })) as never,
    });
    expect(reasons).toEqual(['migrate-legacy']);
  });

  test.skipIf(process.platform !== 'darwin')(
    '原生 fan-helper install-daemon / uninstall-daemon / write-state 真机沙箱验真 (含旧 fan-daemon.py 清理)',
    () => {
      const dir = makeTempDir();
      const helper = resolveNativeHelperPath();
      const supportDir = join(dir, 'support');
      const destHelper = join(supportDir, 'fan-helper');
      const legacyPy = join(supportDir, 'fan-daemon.py');
      const plistPath = join(dir, 'LaunchDaemons', 'com.iyowei.fan.plist');
      const statePath = join(supportDir, 'state.json');
      const socketPath = join(supportDir, 'fan.sock');
      const logPath = join(dir, 'iyowei-fan.log');
      const stubLaunchctl = join(dir, 'stub-launchctl');

      writeFileSync(
        stubLaunchctl,
        '#!/bin/sh\nif [ "$1" = "print" ]; then exit 113; fi\nexit 0\n',
        'utf8',
      );
      chmodSync(stubLaunchctl, 0o755);

      const ws = spawnSync(
        helper,
        [
          'write-state',
          statePath,
          '{"version":1,"updatedAt":"","fans":{"0":{"mode":"auto"}}}\n',
        ],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(ws.status, ws.stderr).toBe(0);
      writeFileSync(legacyPy, '#!/usr/bin/python3\n', 'utf8');

      const plistBody = buildLaunchDaemonPlist({
        daemonScriptPath: destHelper,
        statePath,
        socketPath,
        logPath,
      });
      const inst = spawnSync(
        helper,
        [
          'install-daemon',
          plistPath,
          plistBody,
          destHelper,
          FAN_DAEMON_LABEL,
          stubLaunchctl,
        ],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(inst.status, inst.stderr).toBe(0);
      expect(existsSync(destHelper)).toBe(true);
      expect(statSync(destHelper).mode % 512).toBe(0o555);
      expect(readFileSync(plistPath, 'utf8')).toBe(plistBody);
      expect(existsSync(legacyPy)).toBe(false);

      const uninst = spawnSync(
        helper,
        [
          'uninstall-daemon',
          plistPath,
          destHelper,
          FAN_DAEMON_LABEL,
          stubLaunchctl,
          socketPath,
          '1',
          statePath,
          logPath,
        ],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(uninst.status, uninst.stderr).toBe(0);
      expect(existsSync(plistPath)).toBe(false);
      expect(existsSync(destHelper)).toBe(false);
      expect(existsSync(statePath)).toBe(false);
    },
    25_000,
  );
});

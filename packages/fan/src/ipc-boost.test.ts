/**
 * 本地守护 Unix Socket IPC `boostTempC` 积极散热协同与非法阈值拦截测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { createFanController } from './controller.ts';
import {
  DUAL_IPC_FANS,
  type LiveFakeDaemon,
  createIpcTestSandbox,
  resolveNativeTestHarness,
} from './ipc.fixtures.ts';
import { createMacOsDaemonIpc } from './ipc.ts';
import { resolveNativeHelperPath } from './native-helper.ts';
import { createMacOsFanStateStore } from './state.ts';
import type { FanInfo, PersistDaemonStatus } from './types.ts';

const NATIVE_HARNESS = resolveNativeTestHarness();
const NATIVE_HELPER = resolveNativeHelperPath();
const sandbox = createIpcTestSandbox(NATIVE_HARNESS);

afterEach(() => {
  sandbox.cleanup();
}, 30_000);

function makeDaemonStatus(
  dir: string,
  statePath: string,
  socketPath: string,
): PersistDaemonStatus {
  return {
    installed: true,
    running: true,
    label: 'com.iyowei.fan',
    plistPath: join(dir, 'plist'),
    daemonScriptPath: join(dir, 'fan-helper'),
    statePath,
    socketPath,
    ipcReady: true,
    logPath: join(dir, 'fan.log'),
    state: null,
  };
}

function readFansFromDaemon(daemon: LiveFakeDaemon): FanInfo[] {
  const tr = daemon.readTrace();
  return DUAL_IPC_FANS.map((f) => {
    const cur = tr.fans[String(f.index)]!;
    return {
      ...f,
      mode: cur.mode as 'auto' | 'manual',
      targetRpm: cur.target,
      actualRpm: cur.target,
    };
  });
}

describe('本地守护 IPC 积极散热协同与 boostTempC 契约', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '高温 (62°C) 下 auto 立即提速、setBoostTemp(70) 释放、default 重提速与 reattach 同步磁盘配置',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');
      const daemon = sandbox.startFakeIpcDaemon({
        dir,
        socketPath,
        statePath,
        tempC: 62.0,
      });

      const ipc = createMacOsDaemonIpc({
        socketPath,
        platform: 'darwin',
        helperBin: NATIVE_HELPER,
        requireRootSocket: false,
      });
      const stateStore = createMacOsFanStateStore({
        statePath,
        platform: 'darwin',
      });
      const fan = createFanController({
        transport: {
          readFans: () => readFansFromDaemon(daemon),
          applyWrites() {
            throw new Error('must route via IPC');
          },
          isMacsFanControlRunning: () => false,
          readHotspotTempC: () => 62.0,
        },
        stateStore,
        daemonIpc: ipc,
        ensureDaemon: () => ({
          action: 'unchanged',
          status: makeDaemonStatus(dir, statePath, socketPath),
        }),
        platform: 'darwin',
      });

      const hotAuto = fan.auto();
      expect(hotAuto.didPersist).toBe(true);
      expect(hotAuto.persisted?.fans).toEqual({
        '0': { mode: 'auto' },
        '1': { mode: 'auto' },
      });
      expect(hotAuto.fans.every((f) => f.mode === 'manual')).toBe(true);
      expect(hotAuto.fans[0]!.targetRpm).toBeGreaterThan(2000);

      // 提高阈值至 70°C (62°C <= 67°C 释放线) -> 落盘 boostTempC=70 并立即释放回 macOS auto
      const raised = fan.setBoostTemp({ temp: 70 });
      expect(raised.didPersist).toBe(true);
      expect(raised.persisted?.boostTempC).toBe(70);
      expect(raised.fans.every((f) => f.mode === 'auto')).toBe(true);

      // 恢复默认 45°C -> 清除 boostTempC 且 62°C > 45°C 立即重新积极散热
      const resetRes = fan.setBoostTemp({ temp: 'default' });
      expect(resetRes.didPersist).toBe(true);
      expect(resetRes.persisted?.boostTempC).toBeUndefined();
      expect(resetRes.fans.every((f) => f.mode === 'manual')).toBe(true);

      // auto --once 临时脱离守护并交还原生 auto
      const onceAuto = fan.auto({ persist: false });
      expect(onceAuto.didPersist).toBe(false);
      expect(onceAuto.fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(daemon.readTrace().detached).toEqual([0, 1]);

      // 外部先修改 state.json 为 boostTempC=70 再经 apply (reattach=true) 回归: 必须读取最新磁盘阈值并保持 auto
      writeFileSync(
        statePath,
        `${JSON.stringify({
          version: 1,
          updatedAt: '2026-12-06T00:05:00.000Z',
          boostTempC: 70,
          fans: { '0': { mode: 'auto' }, '1': { mode: 'auto' } },
        })}\n`,
        'utf8',
      );
      const reapplied = fan.apply();
      expect(reapplied.fans.every((f) => f.mode === 'auto')).toBe(true);
      expect(daemon.readTrace().detached).toEqual([]);
    },
    30_000,
  );

  test.skipIf(NATIVE_HARNESS === null)(
    '滞回区间 (62°C in (61, 64]) 下原本处于 auto 态调整阈值不误判激活, 且拒绝 5 类非法 boostTempC 载荷',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');
      const daemon = sandbox.startFakeIpcDaemon({
        dir,
        socketPath,
        statePath,
        tempC: 62.0,
      });

      const ipc = createMacOsDaemonIpc({
        socketPath,
        platform: 'darwin',
        helperBin: NATIVE_HELPER,
        requireRootSocket: false,
      });

      // 先将阈值设为 70°C 并保存 auto (62°C 未超 70°C, 硬件保持 auto 态)
      const initRes = ipc.mutate({
        requests: [
          { kind: 'auto', fanIndex: 0 },
          { kind: 'auto', fanIndex: 1 },
        ],
        persist: true,
        updates: { '0': { mode: 'auto' }, '1': { mode: 'auto' } },
        boostTempC: 70,
      });
      expect(initRes.fans.every((f) => f.mode === 'auto')).toBe(true);

      // 再将阈值调至 64°C: 62°C 落入滞回带 (61, 64], 但风扇此前并未处于 manual 态 -> 应保持 auto 不突兀拉起
      const hystRes = ipc.mutate({
        requests: [],
        persist: true,
        boostTempC: 64,
      });
      expect(hystRes.persisted?.boostTempC).toBe(64);
      expect(hystRes.fans.every((f) => f.mode === 'auto')).toBe(true);

      const writesBeforeAttacks = daemon.readTrace().writes;
      const attacks: Array<{ name: string; raw: string; expectCode?: string }> =
        [
          {
            name: 'persist=false 夹带 boostTempC',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: false,
              boostTempC: 55,
            })}\n`,
          },
          {
            name: 'boostTempC 低于下限 (20 < 30)',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [],
              persist: true,
              boostTempC: 20,
            })}\n`,
            expectCode: 'INVALID_TEMPERATURE',
          },
          {
            name: 'boostTempC 高于上限 (90 > 85)',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [],
              persist: true,
              boostTempC: 90,
            })}\n`,
            expectCode: 'INVALID_TEMPERATURE',
          },
          {
            name: 'boostTempC 非法字符串类型',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [],
              persist: true,
              boostTempC: '55',
            })}\n`,
            expectCode: 'INVALID_TEMPERATURE',
          },
          {
            name: '纯 boostTempC 更新夹带多余 updates',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [],
              persist: true,
              boostTempC: 55,
              updates: { '0': { mode: 'auto' } },
            })}\n`,
          },
        ];

      for (const atk of attacks) {
        const resp = sandbox.sendRawSocketPayload(socketPath, atk.raw);
        expect(resp.ok, `Attack "${atk.name}" must fail`).toBe(false);
        if (atk.expectCode !== undefined) {
          expect(resp.code, `Attack "${atk.name}" error code`).toBe(
            atk.expectCode,
          );
        }
      }
      expect(daemon.readTrace().writes).toBe(writesBeforeAttacks);
      expect(ipc.ping()).toBe(true);
    },
    30_000,
  );
});

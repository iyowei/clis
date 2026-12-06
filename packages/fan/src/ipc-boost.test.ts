/**
 * 本地守护 Unix Socket IPC `boostTempC`/`boostFullTempC` 积极散热协同与非法阈值拦截测试。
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

const BOOST_IPC_ATTACKS: ReadonlyArray<{
  name: string;
  raw: string;
  expectCode?: string;
}> = [
  {
    name: 'persist=false 夹带 boostTempC',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [{ kind: 'auto', fanIndex: 0 }], persist: false, boostTempC: 55 })}\n`,
  },
  {
    name: 'boostTempC 低于下限 (20 < 30)',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: 20 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: 'boostTempC 高于上限 (90 > 85)',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: 90 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: 'boostTempC 非法字符串类型',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: '55' })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: '纯 boostTempC 更新夹带多余 updates',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: 55, updates: { '0': { mode: 'auto' } } })}\n`,
  },
  {
    name: 'persist=false 夹带 boostFullTempC',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [{ kind: 'auto', fanIndex: 0 }], persist: false, boostFullTempC: 70 })}\n`,
  },
  {
    name: 'boostFullTempC 低于下限 (30 < 35)',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostFullTempC: 30 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: 'boostFullTempC 高于上限 (100 > 95)',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostFullTempC: 100 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: '起始与满速温差小于 5°C (60..62)',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: 60, boostFullTempC: 62 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: '高起始温度 (64°C) 下单侧重置 boostFullTempC=null 导致 64..63 跨度不足',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostFullTempC: null })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
  {
    name: '低满速 (42°C) 下单侧重置 boostTempC=null 导致 45..42 跨度不足',
    raw: `${JSON.stringify({ v: 1, op: 'mutate', requests: [], persist: true, boostTempC: null, boostFullTempC: 42 })}\n`,
    expectCode: 'INVALID_TEMPERATURE',
  },
];

describe('本地守护 IPC 积极散热协同与 boostTempC 契约', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '高温 (62°C) 下 auto 立即提速、setBoostTemp(70..88) 释放、default 重提速与 reattach 同步磁盘配置',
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

      // 提高曲线至 70..88°C (62°C <= 67°C 释放线) -> 落盘双阈值并立即释放回 macOS auto
      const raised = fan.setBoostTemp({ temp: '70..88' });
      expect(raised.didPersist).toBe(true);
      expect(raised.persisted?.boostTempC).toBe(70);
      expect(raised.persisted?.boostFullTempC).toBe(88);
      expect(raised.fans.every((f) => f.mode === 'auto')).toBe(true);

      // 在满速 88°C 基础上单改起始温度为 68°C -> 保留 boostFullTempC=88 并仍保持 auto
      const tunedStart = fan.setBoostTemp({ temp: 68 });
      expect(tunedStart.persisted?.boostTempC).toBe(68);
      expect(tunedStart.persisted?.boostFullTempC).toBe(88);
      expect(tunedStart.fans.every((f) => f.mode === 'auto')).toBe(true);

      // 恢复默认 45..63°C -> 同时清除 boostTempC 与 boostFullTempC, 62°C > 45°C 立即重新积极散热
      const resetRes = fan.setBoostTemp({ temp: 'default' });
      expect(resetRes.didPersist).toBe(true);
      expect(resetRes.persisted?.boostTempC).toBeUndefined();
      expect(resetRes.persisted?.boostFullTempC).toBeUndefined();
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

      // 单阈值旧版 (@iyowei/fan@1.8.0) 仅含 boostTempC=70 的磁盘状态下: IPC 单参调起始温度至 55°C 须物化派生满速 88°C 而非跌回 63°C
      const legacyTuned = fan.setBoostTemp({ temp: 55 });
      expect(legacyTuned.persisted?.boostTempC).toBe(55);
      expect(legacyTuned.persisted?.boostFullTempC).toBe(88);
    },
    30_000,
  );

  test.skipIf(NATIVE_HARNESS === null)(
    '滞回区间 (62°C in (61, 64]) 下原本处于 auto 态调整阈值不误判激活, 且拒绝 11 类非法 boost 载荷',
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

      // 先将曲线设为 70..88°C 并保存 auto (62°C 未超 70°C, 硬件保持 auto 态)
      const initRes = ipc.mutate({
        requests: [
          { kind: 'auto', fanIndex: 0 },
          { kind: 'auto', fanIndex: 1 },
        ],
        persist: true,
        updates: { '0': { mode: 'auto' }, '1': { mode: 'auto' } },
        boostTempC: 70,
        boostFullTempC: 88,
      });
      expect(initRes.fans.every((f) => f.mode === 'auto')).toBe(true);

      // 再将起始温度调至 64°C (保留满速 88°C): 62°C 落入滞回带 (61, 64], 但风扇此前并未处于 manual 态 -> 应保持 auto 不突兀拉起
      const hystRes = ipc.mutate({
        requests: [],
        persist: true,
        boostTempC: 64,
      });
      expect(hystRes.persisted?.boostTempC).toBe(64);
      expect(hystRes.persisted?.boostFullTempC).toBe(88);
      expect(hystRes.fans.every((f) => f.mode === 'auto')).toBe(true);

      const writesBeforeAttacks = daemon.readTrace().writes;
      for (const atk of BOOST_IPC_ATTACKS) {
        const resp = sandbox.sendRawSocketPayload(socketPath, atk.raw);
        expect(resp.ok, `Attack "${atk.name}" must fail`).toBe(false);
        if (atk.expectCode !== undefined) {
          expect(resp.code, `Attack "${atk.name}" error code`).toBe(
            atk.expectCode,
          );
        }
      }
      // 极值/边界浮点越界回显不溢出 inf、不截断、不出 -0、不把 85.04/29.96/95.04/34.96 舍入进合法区间
      for (const [key, rawNum, expectSub] of [
        ['boostTempC', '1e308', '1e+308'],
        ['boostTempC', '-1e308', '-1e+308'],
        ['boostTempC', '1e100', '1e+100'],
        ['boostTempC', '-0.01', '-0.01'],
        ['boostTempC', '85.04', '85.04'],
        ['boostTempC', '29.96', '29.96'],
        ['boostFullTempC', '95.04', '95.04'],
        ['boostFullTempC', '34.96', '34.96'],
      ] as const) {
        const raw = `{"v":1,"op":"mutate","requests":[],"persist":true,"${key}":${rawNum}}\n`;
        const resp = sandbox.sendRawSocketPayload(socketPath, raw);
        expect(resp.ok, `${key}=${rawNum} must fail`).toBe(false);
        expect(resp.code).toBe('INVALID_TEMPERATURE');
        expect(resp.message).toContain(expectSub);
        expect(resp.message).not.toMatch(/inf|-0°C/i);
      }
      expect(daemon.readTrace().writes).toBe(writesBeforeAttacks);
      expect(ipc.ping()).toBe(true);
    },
    30_000,
  );
});

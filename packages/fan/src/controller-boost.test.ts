/**
 * `createFanController` 积极散热阈值 (`boostTempC`)、高温直连路径与守护漂移判定契约测试。
 */
import { describe, expect, test } from 'bun:test';

import { createFanController } from './controller.ts';
import { FanError, isFanError } from './errors.ts';
import { computePercent } from './speed.ts';
import { mergePersistedState } from './state.ts';
import { hasPostDaemonDrift } from './thermal.ts';
import type {
  FanInfo,
  FanPersistedState,
  FanStateStore,
  FanTransport,
  FanWriteRequest,
} from './types.ts';

function makeMemoryStateStore(
  initial: FanPersistedState | null = null,
): FanStateStore {
  let current = initial;
  return {
    path: '/memory/state.json',
    read: () => current,
    write(next) {
      current = next;
    },
  };
}

function makeFakeTransport(initialFans: FanInfo[]): {
  transport: FanTransport;
  writes: FanWriteRequest[][];
} {
  const state = initialFans.map((f) => ({ ...f }));
  const writes: FanWriteRequest[][] = [];

  return {
    writes,
    transport: {
      readFans: () => state.map((f) => ({ ...f })),
      applyWrites(requests) {
        writes.push([...requests]);
        for (const req of requests) {
          const fan = state.find((f) => f.index === req.fanIndex);
          if (fan === undefined) continue;
          if (req.kind === 'auto') {
            fan.mode = 'auto';
            fan.targetRpm = 0;
            fan.actualRpm = 0;
            fan.percent = 0;
          } else {
            fan.mode = 'manual';
            fan.targetRpm = req.targetRpm;
            fan.actualRpm = req.targetRpm;
            fan.percent = computePercent(fan.actualRpm, fan.minRpm, fan.maxRpm);
          }
        }
        return state.map((f) => ({ ...f }));
      },
      isMacsFanControlRunning: () => false,
    },
  };
}

const DUAL_FANS: FanInfo[] = [
  {
    index: 0,
    actualRpm: 0,
    targetRpm: 0,
    minRpm: 1350,
    maxRpm: 6250,
    mode: 'auto',
    percent: 0,
  },
  {
    index: 1,
    actualRpm: 0,
    targetRpm: 0,
    minRpm: 1350,
    maxRpm: 6750,
    mode: 'auto',
    percent: 0,
  },
];

describe('createFanController 积极散热阈值与直连热保护契约', () => {
  test('高温直连路径下 auto 即时积极散热、setBoostTemp 调高阈值即时释放与恢复默认重提速', () => {
    let liveTemp = 83.7;
    const { transport } = makeFakeTransport(DUAL_FANS);
    transport.readHotspotTempC = () => liveTemp;
    const stateStore = makeMemoryStateStore();
    const fan = createFanController({ transport, stateStore });

    const hotAuto = fan.auto();
    expect(hotAuto.didPersist).toBe(true);
    expect(hotAuto.persisted?.fans).toEqual({
      '0': { mode: 'auto' },
      '1': { mode: 'auto' },
    });
    expect(hotAuto.fans.every((f) => f.mode === 'manual')).toBe(true);
    expect(hotAuto.fans[0]!.targetRpm).toBeGreaterThan(4500);
    expect(hotAuto.fans[1]!.targetRpm).toBeGreaterThan(
      hotAuto.fans[0]!.targetRpm,
    );

    // 降温至 55°C 并把阈值提高到 60°C (55 <= 57 释放线) -> 释放回 auto
    liveTemp = 55;
    const raised = fan.setBoostTemp({ temp: 60 });
    expect(raised.persisted?.boostTempC).toBe(60);
    expect(raised.fans.every((f) => f.mode === 'auto')).toBe(true);

    // 恢复默认 45°C -> 55°C > 45°C 立即重新积极散热
    const reset = fan.setBoostTemp({ temp: 'default' });
    expect(reset.persisted?.boostTempC).toBeUndefined();
    expect(reset.fans.every((f) => f.mode === 'manual')).toBe(true);

    // 低温 floor 已稳守 3000 RPM 时仅调高 boostTempC -> 目标转速未变, 应跳过冗余硬件写入
    liveTemp = 40;
    const { transport: coolTransport, writes: coolWrites } =
      makeFakeTransport(DUAL_FANS);
    coolTransport.readHotspotTempC = () => liveTemp;
    const coolFan = createFanController({
      transport: coolTransport,
      stateStore: makeMemoryStateStore(),
    });
    coolFan.set({ speed: '3000' });
    expect(coolWrites).toHaveLength(1);
    coolFan.setBoostTemp({ temp: 60 });
    expect(coolWrites).toHaveLength(1);

    // --once 不触发积极散热
    const onceAuto = fan.auto({ persist: false });
    expect(onceAuto.fans.every((f) => f.mode === 'auto')).toBe(true);
  });

  test('stateStore.read() 抛 PERMISSION_DENIED 时持久化写操作直接阻断, 不静默覆盖既有配置', () => {
    const { transport, writes } = makeFakeTransport(DUAL_FANS);
    let wrote = false;
    const lockedStore: FanStateStore = {
      path: '/memory/locked-state.json',
      read() {
        throw new FanError('PERMISSION_DENIED', '无法读取 state.json: EACCES');
      },
      write() {
        wrote = true;
      },
    };
    const fan = createFanController({ transport, stateStore: lockedStore });

    for (const action of [
      () => fan.auto(),
      () => fan.set({ speed: '50%' }),
      () => fan.setBoostTemp({ temp: 55 }),
    ]) {
      try {
        action();
        throw new Error('Expected PERMISSION_DENIED');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
        }
      }
    }
    expect(writes).toHaveLength(0);
    expect(wrote).toBe(false);
  });

  test('setBoostTemp 优先透出 UNSUPPORTED_PLATFORM 与 no_fans, 且 mergePersistedState 拒绝非法 boostTempUpdate', () => {
    const linuxTransport: FanTransport = {
      readFans() {
        throw new FanError('UNSUPPORTED_PLATFORM', '仅支持 macOS');
      },
      applyWrites() {
        throw new FanError('UNSUPPORTED_PLATFORM', '仅支持 macOS');
      },
      isMacsFanControlRunning: () => false,
    };
    const linuxFan = createFanController({
      transport: linuxTransport,
      platform: 'linux',
    });
    try {
      linuxFan.setBoostTemp({ temp: 55 });
      throw new Error('Expected UNSUPPORTED_PLATFORM');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) {
        expect(err.code).toBe('UNSUPPORTED_PLATFORM');
      }
    }

    const emptyFan = createFanController({
      transport: makeFakeTransport([]).transport,
      stateStore: makeMemoryStateStore(),
    });
    try {
      emptyFan.setBoostTemp({ temp: 55 });
      throw new Error('Expected SMC_UNAVAILABLE');
    } catch (err) {
      expect(isFanError(err)).toBe(true);
      if (isFanError(err)) {
        expect(err.code).toBe('SMC_UNAVAILABLE');
        expect(err.details?.reason).toBe('no_fans');
      }
    }

    // mergePersistedState 遇到越界/NaN boostTempUpdate 必须抛 INVALID_TEMPERATURE 而非静默清空
    const base: FanPersistedState = {
      version: 1,
      updatedAt: '2026-12-06T00:00:00.000Z',
      boostTempC: 55,
      fans: { '0': { mode: 'auto' } },
    };
    for (const badTemp of [Number.NaN, 20, 90, Number.POSITIVE_INFINITY]) {
      try {
        mergePersistedState(base, {}, undefined, badTemp);
        throw new Error(`Expected INVALID_TEMPERATURE for ${String(badTemp)}`);
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('INVALID_TEMPERATURE');
        }
      }
    }
  });
});

describe('createFanController 守护高温协同与漂移判定契约', () => {
  test('hasPostDaemonDrift 正确放行高温 auto 提速与 floor 合法降温回落, 精准拦截异常漂移', () => {
    const hotAutoFan: FanInfo = {
      index: 0,
      actualRpm: 3400,
      targetRpm: 3400,
      minRpm: 1350,
      maxRpm: 6250,
      mode: 'manual',
      percent: 41.8,
    };
    const coolAutoFan: FanInfo = {
      ...hotAutoFan,
      actualRpm: 0,
      targetRpm: 0,
      mode: 'auto',
      percent: 0,
    };

    const autoPersisted: FanPersistedState = {
      version: 1,
      updatedAt: '2026-12-06T00:00:00.000Z',
      fans: { '0': { mode: 'auto' } },
    };
    const floorPersisted: FanPersistedState = {
      version: 1,
      updatedAt: '2026-12-06T00:00:00.000Z',
      fans: {
        '0': { mode: 'manual', kind: 'rpm', value: 3000, strategy: 'floor' },
      },
    };

    // 高温 (60°C > 45°C) 下持久化 auto 已积极提速 -> 不漂移; 仍停在 auto 且与 req 不符 -> 判定漂移
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [hotAutoFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 3400 }],
        persisted: autoPersisted,
        hotspotTempC: 60,
      }),
    ).toBe(false);
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [coolAutoFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 3400 }],
        persisted: autoPersisted,
        hotspotTempC: 60,
      }),
    ).toBe(true);

    // R2-B2: 硬件仍与刚写入的 req 吻合但温度在守护启动瞬间跨过阈值/释放线 -> 不漂移, 绝不触发反方向重复写!
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [hotAutoFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 3400 }],
        persisted: autoPersisted,
        hotspotTempC: 41,
      }),
    ).toBe(false);
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [coolAutoFan],
        requests: [{ kind: 'auto', fanIndex: 0 }],
        persisted: autoPersisted,
        hotspotTempC: 47,
      }),
    ).toBe(false);

    // 迟滞区间 (43.5°C in (42, 45]) 下 auto 无论维持 manual 或已释放 auto 均合法不打回
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [hotAutoFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 2000 }],
        persisted: autoPersisted,
        hotspotTempC: 43.5,
      }),
    ).toBe(false);
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [coolAutoFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 2000 }],
        persisted: autoPersisted,
        hotspotTempC: 43.5,
      }),
    ).toBe(false);

    // floor 模式下先前提速到 5200 RPM, 守护重启后温度回落到下限 3000 RPM -> 仍 >= baseFloorRpm, 不误判漂移
    const cooledFloorFan: FanInfo = {
      ...hotAutoFan,
      actualRpm: 3000,
      targetRpm: 3000,
      mode: 'manual',
    };
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [cooledFloorFan],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 5200 }],
        persisted: floorPersisted,
        hotspotTempC: 42,
      }),
    ).toBe(false);
    // 但若掉到下限 3000 以下 (2200 RPM) 则立即判为漂移
    expect(
      hasPostDaemonDrift({
        postDaemonFans: [{ ...cooledFloorFan, targetRpm: 2200 }],
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 5200 }],
        persisted: floorPersisted,
        hotspotTempC: 42,
      }),
    ).toBe(true);
  });

  test('floor 模式下守护因高温合法上调转速时不误判为漂移打回, 且浮点极值按显示整数边界一致校验', () => {
    const floatFans: FanInfo[] = [
      {
        index: 0,
        actualRpm: 2310,
        targetRpm: 0,
        minRpm: 2317.4,
        maxRpm: 6799.6,
        mode: 'auto',
        percent: 0,
      },
    ];
    const { transport, writes } = makeFakeTransport(floatFans);
    const stateStore = makeMemoryStateStore();
    const fan = createFanController({
      transport,
      stateStore,
      ensureDaemon: () => {
        // 模拟 88°C 高温下守护启动后将 3000 下限合法拉高到 5200 RPM
        transport.applyWrites([
          { kind: 'manual', fanIndex: 0, targetRpm: 5200 },
        ]);
        return {
          action: 'installed',
          status: {
            installed: true,
            running: true,
            label: 'com.iyowei.fan',
            plistPath: '/stub/plist',
            daemonScriptPath: '/stub/fan-helper',
            statePath: '/memory/state.json',
            logPath: '/stub/fan.log',
            state: null,
          },
        };
      },
    });

    const floorBoosted = fan.set({ speed: '3000' });
    expect(floorBoosted.fans[0]?.targetRpm).toBe(5200);
    // 第 1 次写 3000 + 第 2 次模拟守护高温提速至 5200 (不得触发第 3 次打回 3000!)
    expect(writes).toHaveLength(2);

    // 面板显示 2317-6800 时输入 2317 或 6800 均合法通过并夹逼至硬件浮点极值
    expect(
      fan.set({ speed: '6800', persist: false }).fans[0]?.targetRpm,
    ).toBeCloseTo(6799.6, 1);
    expect(
      fan.set({ speed: '2317', persist: false }).fans[0]?.targetRpm,
    ).toBeCloseTo(2317.4, 1);
  });
});

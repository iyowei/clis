/**
 * `liveSettle` 热保护合法降温回落、实时温度刷新与 `--once` 外部覆盖告警回归测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runCli } from './cli.ts';

const tempHomes: string[] = [];

afterEach(() => {
  for (const dir of tempHomes.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

function makeIsolatedHome(): string {
  const dir = mkdtempSync(join(tmpdir(), 'fan-boost-settle-'));
  tempHomes.push(dir);
  return dir;
}

describe('liveSettle 热保护合法降温与 --once 覆盖检测回归', () => {
  test('auto/floor 合法降温不误报覆盖且实时刷新温度, --once 被外力切回 auto 仍准确告警', async () => {
    const home = makeIsolatedHome();

    // 1. persisted=auto 积极散热后在 liveSettle 期间降温回落到 auto, 刷新温度且不误报覆盖
    let autoPolls = 0;
    const autoChunks: string[] = [];
    const autoCode = await runCli(['auto'], {
      transport: {
        readFans: () => {
          autoPolls += 1;
          const cooled = autoPolls >= 2;
          return [
            {
              index: 0,
              actualRpm: cooled ? 0 : 1800,
              targetRpm: cooled ? 0 : 2600,
              minRpm: 1350,
              maxRpm: 6250,
              mode: cooled ? 'auto' : 'manual',
              percent: cooled ? 0 : 9.2,
            },
          ];
        },
        readHotspotTempC: () => (autoPolls >= 2 ? 41.0 : 58.0),
        applyWrites: () => [
          {
            index: 0,
            actualRpm: 1800,
            targetRpm: 2600,
            minRpm: 1350,
            maxRpm: 6250,
            mode: 'manual',
            percent: 9.2,
          },
        ],
        isMacsFanControlRunning: () => false,
      },
      stateStore: {
        path: '/stub/state.json',
        read: () => ({
          version: 1,
          updatedAt: '2026-12-06T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        }),
        write: () => {},
      },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      rawWrite: (c) => autoChunks.push(c),
      liveSettle: true,
      settleIntervalMs: 5,
      settleMaxMs: 200,
    });
    expect(autoCode).toBe(0);
    const autoFinal = autoChunks[autoChunks.length - 1] ?? '';
    expect(autoFinal).not.toContain('手动转速已被切回自动温控');
    expect(autoFinal).toContain('41.0°C');

    // 2. persisted=floor (3000 RPM) 先高温提到 4800 RPM, liveSettle 期间合法回落到 3000 RPM -> 不误报覆盖
    let floorPolls = 0;
    const floorChunks: string[] = [];
    const floorCode = await runCli(['set', '3000'], {
      transport: {
        readFans: () => {
          floorPolls += 1;
          const cooled = floorPolls >= 2;
          return [
            {
              index: 0,
              actualRpm: cooled ? 3000 : 3200,
              targetRpm: cooled ? 3000 : 4800,
              minRpm: 1350,
              maxRpm: 6250,
              mode: 'manual',
              percent: cooled ? 33.7 : 37.8,
            },
          ];
        },
        readHotspotTempC: () => (floorPolls >= 2 ? 43.0 : 80.0),
        applyWrites: () => [
          {
            index: 0,
            actualRpm: 3200,
            targetRpm: 4800,
            minRpm: 1350,
            maxRpm: 6250,
            mode: 'manual',
            percent: 37.8,
          },
        ],
        isMacsFanControlRunning: () => false,
      },
      stateStore: {
        path: '/stub/state.json',
        read: () => ({
          version: 1,
          updatedAt: '2026-12-06T00:00:00Z',
          fans: {
            '0': {
              mode: 'manual',
              kind: 'rpm',
              value: 3000,
              strategy: 'floor',
            },
          },
        }),
        write: () => {},
      },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      rawWrite: (c) => floorChunks.push(c),
      liveSettle: true,
      settleIntervalMs: 5,
      settleMaxMs: 200,
    });
    expect(floorCode).toBe(0);
    expect(floorChunks[floorChunks.length - 1] ?? '').not.toContain(
      '手动转速已被切回自动温控',
    );

    // 3. 磁盘持久化为 auto 时执行 set 4000 --once, 被外部拉回 auto 仍必须触发覆盖告警!
    let oncePolls = 0;
    const onceChunks: string[] = [];
    const onceCode = await runCli(['set', '4000', '--once'], {
      transport: {
        readFans: () => {
          oncePolls += 1;
          return [
            {
              index: 0,
              actualRpm: oncePolls >= 2 ? 1400 : 2200,
              targetRpm: oncePolls >= 2 ? 0 : 4000,
              minRpm: 1350,
              maxRpm: 6250,
              mode: oncePolls >= 2 ? 'auto' : 'manual',
              percent: oncePolls >= 2 ? 1.0 : 17.3,
            },
          ];
        },
        readHotspotTempC: () => 40.0,
        applyWrites: () => [
          {
            index: 0,
            actualRpm: 2200,
            targetRpm: 4000,
            minRpm: 1350,
            maxRpm: 6250,
            mode: 'manual',
            percent: 17.3,
          },
        ],
        isMacsFanControlRunning: () => false,
      },
      stateStore: {
        path: '/stub/state.json',
        read: () => ({
          version: 1,
          updatedAt: '2026-12-06T00:00:00Z',
          fans: { '0': { mode: 'auto' } },
        }),
        write: () => {},
      },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      rawWrite: (c) => onceChunks.push(c),
      liveSettle: true,
      settleIntervalMs: 5,
      settleMaxMs: 200,
    });
    expect(onceCode).toBe(0);
    expect(onceChunks[onceChunks.length - 1] ?? '').toContain(
      '手动转速已被切回自动温控',
    );
  });
});

describe('fan boost 无温控预设跳过 liveSettle 回归', () => {
  test('尚无温控预设 (fans 为空) 且原生 auto 低速运转时, fan boost 55 不进入 liveSettle 也不误报降速停转', async () => {
    const home = makeIsolatedHome();
    let reads = 0;
    const outLines: string[] = [];
    const rawChunks: string[] = [];
    const code = await runCli(['boost', '55'], {
      transport: {
        readFans: () => {
          reads += 1;
          return [
            {
              index: 0,
              actualRpm: 1411,
              targetRpm: 1411,
              minRpm: 1350,
              maxRpm: 6250,
              mode: 'auto',
              percent: 1.2,
            },
          ];
        },
        readHotspotTempC: () => 40.0,
        applyWrites: () => {
          throw new Error('Must not write hardware when no preset exists');
        },
        isMacsFanControlRunning: () => false,
      },
      stateStore: {
        path: '/stub/state.json',
        read: () => null,
        write: () => {},
      },
      homedir: home,
      env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
      stdoutColor: false,
      stderrColor: false,
      out: (line) => outLines.push(line),
      rawWrite: (chunk) => rawChunks.push(chunk),
      liveSettle: true,
      settleIntervalMs: 5,
      settleMaxMs: 200,
    });
    expect(code).toBe(0);
    expect(reads).toBe(1);
    expect(rawChunks).toEqual([]);
    const rendered = outLines.join('\n');
    expect(rendered).toContain('已保存积极散热曲线 (55°C');
    expect(rendered).not.toContain('降速中');
    expect(rendered).not.toContain('正在等待风扇降速停转');
  });
});

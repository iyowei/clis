/**
 * `thermal.ts` 与 `state.json` `boostTempC`/`boostFullTempC` 契约单元测试:
 * 覆盖默认 45°C->63°C 线性积极散热曲线、双阈值/范围解析校验、双语错误零 CJK 以及 `state.json` 兼容与损坏拦截。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { isFanError } from './errors.ts';
import { mergePersistedState, readPersistedState } from './state.ts';
import {
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_TEMP_C,
  MAX_BOOST_FULL_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_FULL_TEMP_C,
  MIN_BOOST_TEMP_C,
  computeThermalBoostRpm,
  formatTempValue,
  parseBoostFullTempSpec,
  parseBoostRangeSpec,
  parseBoostTempSpec,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal.ts';

const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe('thermal.ts 线性积极散热曲线与双阈值解析', () => {
  test('parseBoostTempSpec / parseBoostFullTempSpec / parseBoostRangeSpec 支持单双参数、.. 范围与 default/reset', () => {
    expect(parseBoostTempSpec(55)).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55')).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55c')).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55.5°C')).toEqual({ kind: 'temp', tempC: 55.5 });
    expect(parseBoostTempSpec('60℃')).toEqual({ kind: 'temp', tempC: 60 });
    expect(parseBoostTempSpec('default')).toEqual({ kind: 'default' });
    expect(parseBoostTempSpec('RESET')).toEqual({ kind: 'default' });
    expect(parseBoostFullTempSpec('63°C')).toBe(63);
    expect(parseBoostFullTempSpec(70.5)).toBe(70.5);
    expect(formatTempValue(45)).toBe('45');
    expect(formatTempValue(45.5)).toBe('45.5');

    expect(parseBoostRangeSpec('50')).toEqual({
      kind: 'start',
      startTempC: 50,
    });
    expect(parseBoostRangeSpec('45', '63')).toEqual({
      kind: 'range',
      startTempC: 45,
      fullTempC: 63,
    });
    expect(parseBoostRangeSpec('45°C..63.5°C')).toEqual({
      kind: 'range',
      startTempC: 45,
      fullTempC: 63.5,
    });
    expect(parseBoostRangeSpec('default')).toEqual({ kind: 'default' });
    expect(parseBoostRangeSpec('RESET')).toEqual({ kind: 'default' });

    const invalidCases: Array<readonly [string | number, (string | number)?]> =
      [
        [MIN_BOOST_TEMP_C - 1],
        [MAX_BOOST_TEMP_C + 1],
        [Number.NaN],
        [''],
        ['abc'],
        ['20°C'],
        ['95C'],
        ['45', MIN_BOOST_FULL_TEMP_C - 1],
        ['45', MAX_BOOST_FULL_TEMP_C + 1],
        ['60', '64'],
        ['60..62'],
        ['45..63', '70'],
        ['default', '63'],
        ['45..'],
        ['..63'],
      ];
    for (const [start, full] of invalidCases) {
      try {
        parseBoostRangeSpec(start, full, 'en');
        throw new Error(
          `Expected INVALID_TEMPERATURE for ${String(start)} ${String(full)}`,
        );
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('INVALID_TEMPERATURE');
          expect(err.message).not.toMatch(/[\u4e00-\u9fff]/);
        }
      }
    }
  });

  test('computeThermalBoostRpm 遵循默认 45°C->63°C 及自定义温区的线性提速曲线', () => {
    expect(DEFAULT_BOOST_TEMP_C).toBe(45);
    expect(DEFAULT_BOOST_FULL_TEMP_C).toBe(63);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 45)).toBe(1350);
    // 54°C 为 45..63°C 线性中点: 1350 + 0.5 * (6250 - 1350) = 3800 RPM
    expect(computeThermalBoostRpm(1350, 1350, 6250, 54)).toBeCloseTo(3800, 1);
    // 63°C 即达满速 6250 RPM; 83.7°C 保持满速 6250 RPM
    expect(computeThermalBoostRpm(1350, 1350, 6250, 63)).toBe(6250);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 83.7)).toBe(6250);

    // 保底下限 3000 RPM 在 48°C (线性算出 ~2167) 时守住 3000, 在 56°C (~4344) 时提速
    expect(computeThermalBoostRpm(3000, 1350, 6250, 48)).toBe(3000);
    expect(computeThermalBoostRpm(3000, 1350, 6250, 56)).toBeCloseTo(4344.4, 0);

    // 自定义 50..70°C 线性区间: 50°C=min, 60°C=3800 (50%), 70°C=6250 (100%)
    expect(computeThermalBoostRpm(1350, 1350, 6250, 50, 50, 70)).toBe(1350);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 60, 50, 70)).toBeCloseTo(
      3800,
      1,
    );
    expect(computeThermalBoostRpm(1350, 1350, 6250, 70, 50, 70)).toBe(6250);

    // 仅传高起始温度 60°C (省略 fullC) 时平滑派生 78°C 满速: 69°C 为中点 3800
    expect(computeThermalBoostRpm(1350, 1350, 6250, 58, 60)).toBe(1350);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 69, 60)).toBeCloseTo(
      3800,
      1,
    );
  });

  test('state.json 向后兼容旧版缺省/高 boostTempC, 支持双阈值合并重置并拦截非法跨度', () => {
    const dir = mkdtempSync(join(tmpdir(), 'fan-boost-state-'));
    tempDirs.push(dir);
    const statePath = join(dir, 'state.json');

    // 旧版无 boostTempC/boostFullTempC 的 state.json 合法读取, 默认解析为 45°C -> 63°C
    writeFileSync(
      statePath,
      JSON.stringify({
        version: 1,
        updatedAt: '2026-12-01T00:00:00Z',
        fans: { '0': { mode: 'auto' } },
      }),
      'utf8',
    );
    const legacy = readPersistedState(statePath);
    expect(legacy?.boostTempC).toBeUndefined();
    expect(legacy?.boostFullTempC).toBeUndefined();
    expect(resolveBoostTempC(legacy)).toBe(45);
    expect(resolveBoostFullTempC(legacy)).toBe(63);

    // 单阈值旧版 (@iyowei/fan@1.8.0) 仅写入高 boostTempC=70 (缺省 boostFullTempC) 必须兼容可读并派生 88°C 满速
    writeFileSync(
      statePath,
      JSON.stringify({
        version: 1,
        updatedAt: '2026-12-05T00:00:00Z',
        boostTempC: 70,
        fans: { '0': { mode: 'auto' } },
      }),
      'utf8',
    );
    const legacyHigh = readPersistedState(statePath);
    expect(legacyHigh?.boostTempC).toBe(70);
    expect(legacyHigh?.boostFullTempC).toBeUndefined();
    expect(resolveBoostFullTempC(legacyHigh)).toBe(88);

    // 合并双阈值 50..70°C 后保留已有风扇条目; 普通写风扇不丢失双阈值; null 双重置
    const withRange = mergePersistedState(
      legacy,
      {},
      '2026-12-06T00:00:00Z',
      50,
      70,
    );
    expect(withRange.boostTempC).toBe(50);
    expect(withRange.boostFullTempC).toBe(70);
    expect(withRange.fans).toEqual({ '0': { mode: 'auto' } });

    const afterSet = mergePersistedState(
      withRange,
      {
        '0': { mode: 'manual', kind: 'percent', value: 40, strategy: 'floor' },
      },
      '2026-12-06T00:01:00Z',
    );
    expect(afterSet.boostTempC).toBe(50);
    expect(afterSet.boostFullTempC).toBe(70);

    const reset = mergePersistedState(
      afterSet,
      {},
      '2026-12-06T00:02:00Z',
      null,
      null,
    );
    expect(reset.boostTempC).toBeUndefined();
    expect(reset.boostFullTempC).toBeUndefined();
    expect(resolveBoostTempC(reset)).toBe(45);
    expect(resolveBoostFullTempC(reset)).toBe(63);

    // 写入合法双阈值往返一致; 越界或跨度 < 5°C 抛 STATE_CORRUPT
    writeFileSync(statePath, JSON.stringify(withRange), 'utf8');
    const rt = readPersistedState(statePath);
    expect(rt?.boostTempC).toBe(50);
    expect(rt?.boostFullTempC).toBe(70);

    writeFileSync(
      statePath,
      JSON.stringify({
        version: 1,
        updatedAt: '2026-12-06T00:00:00Z',
        boostTempC: 99,
        fans: {},
      }),
      'utf8',
    );
    expect(() => readPersistedState(statePath)).toThrow(/boostTempC/);

    writeFileSync(
      statePath,
      JSON.stringify({
        version: 1,
        updatedAt: '2026-12-06T00:00:00Z',
        boostTempC: 60,
        boostFullTempC: 62,
        fans: {},
      }),
      'utf8',
    );
    expect(() => readPersistedState(statePath)).toThrow(/boostFullTempC/);
  });
});

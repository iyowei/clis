/**
 * `thermal.ts` 与 `state.json` `boostTempC` 契约单元测试:
 * 覆盖默认 45°C 积极散热曲线、自定义阈值解析/范围校验、双语错误零 CJK 以及 `state.json` 读写兼容与损坏拦截。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { isFanError } from './errors.ts';
import { mergePersistedState, readPersistedState } from './state.ts';
import {
  DEFAULT_BOOST_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_TEMP_C,
  computeThermalBoostRpm,
  formatTempValue,
  parseBoostTempSpec,
  resolveBoostTempC,
} from './thermal.ts';

const tempDirs: string[] = [];

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe('thermal.ts 积极散热曲线与阈值解析', () => {
  test('parseBoostTempSpec 支持数字、带单位字符串与 default/reset, 并拒绝越界与非法格式', () => {
    expect(parseBoostTempSpec(55)).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55')).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55c')).toEqual({ kind: 'temp', tempC: 55 });
    expect(parseBoostTempSpec('55.5°C')).toEqual({ kind: 'temp', tempC: 55.5 });
    expect(parseBoostTempSpec('60℃')).toEqual({ kind: 'temp', tempC: 60 });
    expect(parseBoostTempSpec('default')).toEqual({ kind: 'default' });
    expect(parseBoostTempSpec('RESET')).toEqual({ kind: 'default' });
    expect(formatTempValue(45)).toBe('45');
    expect(formatTempValue(45.5)).toBe('45.5');

    for (const bad of [
      MIN_BOOST_TEMP_C - 1,
      MAX_BOOST_TEMP_C + 1,
      Number.NaN,
      '',
      'abc',
      '20°C',
      '95C',
    ]) {
      try {
        parseBoostTempSpec(bad, 'en');
        throw new Error(`Expected INVALID_TEMPERATURE for ${String(bad)}`);
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('INVALID_TEMPERATURE');
          expect(err.message).not.toMatch(/[\u4e00-\u9fff]/);
        }
      }
    }
  });

  test('computeThermalBoostRpm 遵循默认 45°C 及自定义起点到 92°C 的二次混合曲线', () => {
    expect(DEFAULT_BOOST_TEMP_C).toBe(45);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 45)).toBe(1350);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 50)).toBeGreaterThan(1500);
    // 83.7°C (真实截图场景) 应积极提速到 ~4922 RPM (而非原地 1411 RPM)
    const at837 = computeThermalBoostRpm(1350, 1350, 6250, 83.7);
    expect(at837).toBeGreaterThan(4800);
    expect(at837).toBeLessThan(5100);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 92)).toBe(6250);

    // 自定义 60°C 阈值: 58°C 守住下限, 65°C 起速
    expect(computeThermalBoostRpm(1350, 1350, 6250, 58, 60)).toBe(1350);
    expect(computeThermalBoostRpm(1350, 1350, 6250, 65, 60)).toBeGreaterThan(
      1350,
    );
  });

  test('state.json 读写向后兼容缺省 boostTempC, 支持合并/重置并拦截越界损坏值', () => {
    const dir = mkdtempSync(join(tmpdir(), 'fan-boost-state-'));
    tempDirs.push(dir);
    const statePath = join(dir, 'state.json');

    // 旧版无 boostTempC 的 state.json 合法读取, 默认解析为 45°C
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
    expect(resolveBoostTempC(legacy)).toBe(45);

    // 合并自定义 55°C 后保留已有风扇条目; 后续普通更新不丢失 boostTempC; 传 null 重置清除
    const with55 = mergePersistedState(legacy, {}, '2026-12-06T00:00:00Z', 55);
    expect(with55.boostTempC).toBe(55);
    expect(with55.fans).toEqual({ '0': { mode: 'auto' } });

    const afterSet = mergePersistedState(
      with55,
      {
        '0': { mode: 'manual', kind: 'percent', value: 40, strategy: 'floor' },
      },
      '2026-12-06T00:01:00Z',
    );
    expect(afterSet.boostTempC).toBe(55);

    const reset = mergePersistedState(
      afterSet,
      {},
      '2026-12-06T00:02:00Z',
      null,
    );
    expect(reset.boostTempC).toBeUndefined();
    expect(resolveBoostTempC(reset)).toBe(45);

    // 写入合法 boostTempC 往返一致; 越界 boostTempC 抛 STATE_CORRUPT
    writeFileSync(statePath, JSON.stringify(with55), 'utf8');
    expect(readPersistedState(statePath)?.boostTempC).toBe(55);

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
  });
});

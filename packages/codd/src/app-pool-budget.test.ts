/**
 * 多应用共享实例单库连接池安全预算推导单测。
 */
import { describe, expect, test } from 'bun:test';

import { computeAppPoolBudget } from './index.ts';

describe('computeAppPoolBudget', () => {
  test('推导多应用共享实例单库连接池安全预算并在吃紧时输出双语告警', () => {
    // 100 连接 / 6 个业务库 (对齐 2C2G 共享库基线): 预留 20, 可用 80, floor(80/6)-2 = 11
    const shared6 = computeAppPoolBudget(100, 6);
    expect(shared6.reservedSystemConnections).toBe(20);
    expect(shared6.usableAppConnections).toBe(80);
    expect(shared6.recommendedMaxPoolSize).toBe(11);
    expect(shared6.tight).toBe(false);
    expect(shared6.warning).toBeUndefined();

    // 100 连接 / 15 个业务库: floor(80/15)-2 = 3 (< 5) 触发 tight 告警
    const tightZh = computeAppPoolBudget(100, 15, 'zh');
    expect(tightZh.recommendedMaxPoolSize).toBe(3);
    expect(tightZh.tight).toBe(true);
    expect(tightZh.warning).toContain('maxPoolSize=3');

    // 英文模式零 CJK
    const tightEn = computeAppPoolBudget(100, 15, 'en');
    expect(tightEn.tight).toBe(true);
    expect(tightEn.summary).not.toMatch(/[\u4e00-\u9fff]/);
    expect(tightEn.warning).not.toMatch(/[\u4e00-\u9fff]/);
  });
});

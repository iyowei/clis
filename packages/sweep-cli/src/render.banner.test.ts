/**
 * 顶栏徽章与状态辅助行契约测试: 验证 SGR 反色徽章同源性、缩进与 OF-10 降级等价。
 */
import { describe, expect, test } from 'bun:test';

import { stripAnsi } from './render.fixtures.ts';
import {
  bannerLine,
  neutralLine,
  statusErrorLine,
  statusWarnLine,
} from './render.ts';

describe('顶栏徽章与状态辅助行', () => {
  test('着色顶栏仅反色品牌徽章并与帮助页同源, 剥色后逐字等价 (OF-10)', () => {
    const colored = bannerLine('初始化向导', true);
    const plain = bannerLine('初始化向导', false);

    expect(colored).toBe(
      '\u001b[1;7m▍ SWEEP \u001b[0m \u001b[1m初始化向导\u001b[0m',
    );
    expect(plain).toBe('▍ SWEEP  初始化向导');
    expect(stripAnsi(colored)).toBe(plain);
  });

  test('状态辅助行 (中性/警示/报错) 保持 2 空格缩进与 OF-10 降级等价', () => {
    for (const [fn, prefix] of [
      [neutralLine, '  ░ '],
      [statusWarnLine, '  ! '],
      [statusErrorLine, '  ✗ '],
    ] as const) {
      const colored = fn('示例状态', true);
      const plain = fn('示例状态', false);
      expect(plain).toBe(`${prefix}示例状态`);
      expect(stripAnsi(colored)).toBe(plain);
    }
  });
});

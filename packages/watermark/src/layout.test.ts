/**
 * 布局纯函数单测: 位置解析 / 裁切 / 选项校验。
 */
import { describe, expect, test } from 'bun:test';

import { isWatermarkError } from './errors.ts';
import {
  NAMED_POSITIONS,
  clipToPaper,
  normalizeOptions,
  normalizePosition,
  planPlacement,
  resolveOrigin,
  scaledSize,
} from './layout.ts';

const paper = { width: 888, height: 188 };
const mark = { width: 140, height: 55 };

describe('resolveOrigin', () => {
  test('命名位置与 gap', () => {
    expect(resolveOrigin('top-left', 18, paper, mark)).toEqual({
      x: 18,
      y: 18,
    });
    expect(resolveOrigin('left-top', 18, paper, mark)).toEqual({
      x: 18,
      y: 18,
    });
    expect(resolveOrigin('top-right', 18, paper, mark)).toEqual({
      x: 888 - 140 - 18,
      y: 18,
    });
    expect(resolveOrigin('right-top', 18, paper, mark)).toEqual({
      x: 888 - 140 - 18,
      y: 18,
    });
    expect(resolveOrigin('bottom-right', 18, paper, mark)).toEqual({
      x: 730,
      y: 188 - 55 - 18,
    });
    expect(resolveOrigin('right-bottom', 18, paper, mark)).toEqual({
      x: 730,
      y: 115,
    });
    expect(resolveOrigin('bottom-left', 18, paper, mark)).toEqual({
      x: 18,
      y: 115,
    });
    expect(resolveOrigin('left-bottom', 18, paper, mark)).toEqual({
      x: 18,
      y: 115,
    });
  });

  test('center 忽略 gap 且取整数像素', () => {
    expect(resolveOrigin('center', 99, paper, mark)).toEqual({ x: 374, y: 67 });
    expect(
      resolveOrigin(
        'center',
        0,
        { width: 11, height: 11 },
        { width: 2, height: 2 },
      ),
    ).toEqual({ x: 5, y: 5 });
    expect(
      resolveOrigin(
        'center',
        0,
        { width: 10, height: 11 },
        { width: 3, height: 4 },
      ),
    ).toEqual({ x: 4, y: 4 });
  });

  test('坐标位置原样返回 (不受 gap 影响, 可为负)', () => {
    expect(resolveOrigin({ x: -5, y: 7 }, 50, paper, mark)).toEqual({
      x: -5,
      y: 7,
    });
  });
});

describe('normalizePosition', () => {
  test('缺省 bottom-right, 大小写与空白不敏感', () => {
    expect(normalizePosition(undefined)).toBe('bottom-right');
    expect(normalizePosition(' Top-Left ' as never)).toBe('top-left');
    for (const name of NAMED_POSITIONS)
      expect(normalizePosition(name)).toBe(name);
  });

  test('坐标取整; 非法值抛 INVALID_ARGUMENT (中英双语)', () => {
    expect(normalizePosition({ x: 1.4, y: 2.6 })).toEqual({ x: 1, y: 3 });
    for (const badPos of [
      'middle',
      '',
      { x: NaN, y: 0 },
      { x: 0, y: Infinity },
      null as never,
    ]) {
      expect(() => normalizePosition(badPos as never)).toThrow();
    }
    try {
      normalizePosition('nope' as never, 'en');
      throw new Error('should throw');
    } catch (error) {
      expect(isWatermarkError(error)).toBe(true);
      expect((error as Error).message).toContain('Invalid watermark position');
    }
  });
});

describe('clipToPaper / planPlacement', () => {
  test('完全内部: 不裁切', () => {
    expect(clipToPaper({ x: 10, y: 10 }, mark, paper)).toEqual({
      left: 0,
      top: 0,
      width: 140,
      height: 55,
    });
  });

  test('四边越界裁切', () => {
    expect(clipToPaper({ x: -20, y: -5 }, mark, paper)).toEqual({
      left: 20,
      top: 5,
      width: 120,
      height: 50,
    });
    expect(clipToPaper({ x: 800, y: 150 }, mark, paper)).toEqual({
      left: 0,
      top: 0,
      width: 88,
      height: 38,
    });
  });

  test('完全在画布外 / 仅边缘相切: null', () => {
    expect(clipToPaper({ x: 888, y: 0 }, mark, paper)).toBeNull();
    expect(clipToPaper({ x: -140, y: 0 }, mark, paper)).toBeNull();
    expect(clipToPaper({ x: 0, y: 500 }, mark, paper)).toBeNull();
  });

  test('水印大于画布: 居中时两侧对称裁切', () => {
    const big = { width: 1000, height: 400 };
    const plan = planPlacement(
      { gap: 8, position: 'center', scale: 1 },
      paper,
      big,
    );
    expect(plan.placement).toMatchObject({ x: -56, y: -106, visible: true });
    expect(plan.clip).toEqual({ left: 56, top: 106, width: 888, height: 188 });
  });

  test('scaledSize 四舍五入且至少 1 像素', () => {
    expect(scaledSize(465, 184, 0.3)).toEqual({ width: 140, height: 55 });
    expect(scaledSize(10, 10, 0.0001)).toEqual({ width: 1, height: 1 });
  });
});

describe('normalizeOptions', () => {
  test('默认值', () => {
    expect(normalizeOptions({})).toEqual({
      gap: 8,
      opacity: 1,
      scale: 1,
      position: 'bottom-right',
      quality: 92,
    });
  });

  test('非法数值逐项拒绝', () => {
    const cases: Array<Parameters<typeof normalizeOptions>[0]> = [
      { gap: -1 },
      { gap: Number.NaN },
      { mark: { opacity: 1.1 } },
      { mark: { opacity: -0.1 } },
      { mark: { opacity: Number.NaN } },
      { mark: { scale: 0 } },
      { mark: { scale: -1 } },
      { mark: { scale: Number.POSITIVE_INFINITY } },
      { output: { quality: 0 } },
      { output: { quality: 101 } },
    ];
    for (const c of cases) expect(() => normalizeOptions(c)).toThrow();
  });

  test('边界值合法', () => {
    expect(
      normalizeOptions({
        gap: 0,
        mark: { opacity: 0, scale: 5 },
        output: { quality: 100 },
      }),
    ).toMatchObject({ gap: 0, opacity: 0, scale: 5, quality: 100 });
  });
});

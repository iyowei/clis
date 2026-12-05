import { describe, expect, test } from 'bun:test';

import { parseArgs } from './args.ts';
import { FAN_VALUE_FLAGS, hasPreDashJson } from './cli-errors.ts';

describe('R19 fan-cli 值槽 -- 与 FAN_VALUE_FLAGS 精确边界', () => {
  test('R19-NB02: FAN_VALUE_FLAGS 不包含幽灵 -f 与可选值 -w/--watch, 不穿透真实 -- 终止符', () => {
    expect(FAN_VALUE_FLAGS.has('-f')).toBe(false);
    expect(FAN_VALUE_FLAGS.has('-w')).toBe(false);
    expect(FAN_VALUE_FLAGS.has('--watch')).toBe(false);
    expect(FAN_VALUE_FLAGS.has('--fan')).toBe(true);

    expect(hasPreDashJson(['status', '-w', '--', '--json'])).toBe(false);
    expect(hasPreDashJson(['status', '--watch', '--', '--json'])).toBe(false);
    expect(hasPreDashJson(['update', '--pm', '--', '--json'])).toBe(true);
  });

  test('R19-NB01: parseArgs 透传子命令在值槽 -- 后仍识别 --json, 真实 -- 后保持透传', () => {
    const upd = parseArgs(['update', '--pm', '--', '--json']);
    expect(upd.ok).toBe(true);
    if (upd.ok) {
      expect(upd.options.command).toBe('update');
      expect(upd.options.json).toBe(true);
      expect(upd.options.updateArgs).toEqual(['--pm', '--']);
    }

    const realEnd = parseArgs(['update', '--', '--json']);
    expect(realEnd.ok).toBe(true);
    if (realEnd.ok) {
      expect(realEnd.options.json).toBe(false);
      expect(realEnd.options.updateArgs).toEqual(['--', '--json']);
    }
  });
});

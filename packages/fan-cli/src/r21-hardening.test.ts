import { describe, expect, test } from 'bun:test';

import { parseArgs } from './args.ts';

describe('R21 fan-cli 参数状态机与 -- 屏障加固', () => {
  test('R21-B07: update --pm --version -- --json --lang en 原位保留 --version 不穿透 -- 屏障', () => {
    const res = parseArgs(
      ['update', '--pm', '--version', '--', '--json', '--lang', 'en'],
      'zh',
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.options.version).toBe(false);
    expect(res.options.json).toBe(false);
    expect(res.options.updateArgs).toEqual([
      '--pm',
      '--version',
      '--',
      '--json',
      '--lang',
      'en',
    ]);
  });

  test('R21-B07: update --pm --lang en -- --json 占位为 --lang=en 且不翻转 json', () => {
    const res = parseArgs(
      ['update', '--pm', '--lang', 'en', '--', '--json'],
      'zh',
    );
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.options.json).toBe(false);
    expect(res.options.lang).toBe('en');
    expect(res.options.updateArgs).toEqual([
      '--lang',
      'en',
      '--pm',
      '--lang=en',
      '--',
      '--json',
    ]);
  });

  test('R21-B07: update --pm --lang=invalid 留给 --pm 优先报缺值, 不抢报 --lang 错', () => {
    const res = parseArgs(['update', '--pm', '--lang=invalid'], 'en');
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.options.updateArgs).toEqual(['--pm', '--lang=invalid']);
  });

  test('R21-B07: 重复 --lang zh ... --lang invalid ... --lang en 报错使用最终有效英文', () => {
    const r1 = parseArgs(
      ['--lang', 'zh', '--lang', 'invalid', '--lang', 'en'],
      'zh',
    );
    expect(r1.ok).toBe(false);
    if (!r1.ok) {
      expect(/[\u4E00-\u9FFF]/.test(r1.message)).toBe(false);
    }

    const r2 = parseArgs(
      ['update', '--lang', 'zh', '--lang', 'invalid', '--lang', 'en'],
      'zh',
    );
    expect(r2.ok).toBe(false);
    if (!r2.ok) {
      expect(/[\u4E00-\u9FFF]/.test(r2.message)).toBe(false);
    }
  });
});

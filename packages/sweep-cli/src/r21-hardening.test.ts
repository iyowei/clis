import { describe, expect, test } from 'bun:test';

import { parseArgs } from './args.ts';

describe('R21 sweep-cli 重复 --lang 最终语言不回退', () => {
  test('R21-B07: --lang zh 后遇错误且尾部指定 --lang en 时全程使用英文', () => {
    const r1 = parseArgs(['--lang', 'zh', '--exclude', '--lang', 'en'], 'zh');
    expect(r1.ok).toBe(false);
    if (!r1.ok) {
      expect(r1.message).toContain('Option --exclude requires a value');
      expect(/[\u4E00-\u9FFF]/.test(r1.message)).toBe(false);
    }

    const r2 = parseArgs(
      ['--lang', 'zh', '--lang', 'invalid', '--lang', 'en'],
      'zh',
    );
    expect(r2.ok).toBe(false);
    if (!r2.ok) {
      expect(/[\u4E00-\u9FFF]/.test(r2.message)).toBe(false);
    }
  });
});

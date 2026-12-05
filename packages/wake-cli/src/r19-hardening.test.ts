import { describe, expect, test } from 'bun:test';

import { parseEarlyPassthrough } from './args-helpers.ts';

describe('R19 wake-cli 子命令值槽 -- 保护', () => {
  test('R19-NB01: update/uninstall/lang 值槽 -- 不截断后续 --json', () => {
    const upd = parseEarlyPassthrough(['update', '--pm', '--', '--json']);
    expect(upd).not.toBeNull();
    expect(upd?.ok).toBe(true);
    if (upd?.ok) {
      expect(upd.options.command).toBe('update');
      expect(upd.options.json).toBe(true);
      expect(upd.options.updateArgs).toEqual(['--pm', '--']);
    }

    const realEnd = parseEarlyPassthrough(['update', '--', '--json']);
    expect(realEnd).not.toBeNull();
    expect(realEnd?.ok).toBe(true);
    if (realEnd?.ok) {
      expect(realEnd.options.json).toBe(false);
      expect(realEnd.options.updateArgs).toEqual(['--', '--json']);
    }
  });
});

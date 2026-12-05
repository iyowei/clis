import { describe, expect, test } from 'bun:test';

import { parseCliArgs } from './args.ts';

describe('R19 codd-cli 子命令值槽 -- 保护', () => {
  test('R19-NB01: update/uninstall/lang 值槽 -- 不截断后续 --json', () => {
    const upd = parseCliArgs(['update', '--pm', '--', '--json']);
    expect(upd.update).toBe(true);
    expect(upd.json).toBe(true);
    expect(upd.updateArgs).toEqual(['--pm', '--']);

    const realEnd = parseCliArgs(['update', '--', '--json']);
    expect(realEnd.update).toBe(true);
    expect(realEnd.json).toBe(false);
    expect(realEnd.updateArgs).toEqual(['--', '--json']);
  });
});

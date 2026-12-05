import { describe, expect, test } from 'bun:test';

import { parseArgs } from './args.ts';
import type { InitIO } from './init-io.ts';
import { checkRoots } from './init-parse.ts';
import { runInit, runInitDefault } from './init.ts';

function makeStubIO(answers: (string | null)[]): {
  io: InitIO;
  prints: string[];
} {
  const prints: string[] = [];
  let idx = 0;
  return {
    prints,
    io: {
      color: false,
      print: (line) => prints.push(line),
      ask: async () => {
        const value = answers[idx] ?? null;
        idx += 1;
        return value;
      },
      confirm: async () => false,
    },
  };
}

describe('R19 sweep-cli init 根拒收与子命令值槽 -- 保护', () => {
  test('R19-B05: checkRoots 与 runInitDefault/runInit 拒绝文件系统根目录且不推荐 / 为默认根', async () => {
    const checked = await checkRoots(
      ['/', 'C:\\', 'C:\\ ', '/Users/demo/work'],
      {
        rootExists: async () => true,
        rootIsDirectory: async () => true,
        firstSymlinkOnRoot: async () => null,
      },
    );
    expect(checked.fsRoots).toEqual(['/', 'C:\\', 'C:\\ ']);
    expect(checked.missing).toEqual([]);

    const writes: string[] = [];
    await expect(
      runInitDefault({
        configPath: '/tmp/sweep-r19-config.json',
        configExists: async () => false,
        configIsDirectory: async () => false,
        firstSymlinkOnTarget: async () => null,
        writeFile: async (p) => {
          writes.push(p);
        },
        home: '/',
        locale: 'en',
        interactive: false,
        color: false,
        print: () => {},
        warn: () => {},
      }),
    ).rejects.toThrow();
    expect(writes).toEqual([]);

    // 交互向导下 HOME=/ 回车不应采用 /, 输入 / 应拒收并重问, 取消时零写盘
    const { io, prints } = makeStubIO(['', '/', null]);
    const res = await runInit({
      configPath: '/tmp/sweep-r19-wizard.json',
      configExists: async () => false,
      configIsDirectory: async () => false,
      rootIsDirectory: async () => true,
      firstSymlinkOnTarget: async () => null,
      firstSymlinkOnRoot: async () => null,
      writeFile: async (p) => {
        writes.push(p);
      },
      home: '/',
      locale: 'en',
      io,
    });
    expect(res.state).toBe('cancelled');
    expect(writes).toEqual([]);
    expect(prints.join('\n')).toContain('Cannot use filesystem root directory');
  });

  test('R19-NB01: 子命令值槽 -- 不截断后续 --json', () => {
    const upd = parseArgs(['update', '--pm', '--', '--json']);
    expect(upd.ok).toBe(true);
    if (upd.ok) {
      expect(upd.options.command).toBe('update');
      expect(upd.options.json).toBe(true);
      expect(upd.options.updateArgs).toEqual(['--pm', '--']);
    }

    const uninst = parseArgs(['uninstall', '--pm', '--', '--json']);
    expect(uninst.ok).toBe(true);
    if (uninst.ok) {
      expect(uninst.options.command).toBe('uninstall');
      expect(uninst.options.json).toBe(true);
      expect(uninst.options.uninstallArgs).toEqual(['--pm', '--']);
    }

    // 真正的终止符 -- 之后的 --json 不得被剥离
    const realEnd = parseArgs(['update', '--', '--json']);
    expect(realEnd.ok).toBe(true);
    if (realEnd.ok) {
      expect(realEnd.options.json).toBe(false);
      expect(realEnd.options.updateArgs).toEqual(['--', '--json']);
    }
  });
});

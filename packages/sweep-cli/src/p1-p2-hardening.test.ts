/**
 * `sweep-cli` P1/P2 加固回归: JSON 输出 U+2028/U+2029 转义与 Win32 盘符相对根拦截。
 */
import { describe, expect, test } from 'bun:test';

import type { SweepPlan, SweepReport, SweepSummary } from '@iyowei/sweep';

import {
  formatSweepErrorJson,
  formatSweepPlanJson,
  formatSweepRunJson,
  stringifyCliJson,
} from './cli-json.ts';
import type { InitIO } from './init-io.ts';
import { checkRoots, isAnyFilesystemRoot } from './init-parse.ts';
import { runInit } from './init.ts';

const LS = '\u2028';
const PS = '\u2029';

describe('P2 JSON 输出转义 U+2028/U+2029 行分隔符', () => {
  test('plan/run/error JSON 不含原始 U+2028/U+2029 且 JSON.parse 往返等价', () => {
    const root = `/w${LS}root`;
    const target = `/w${LS}root/app${PS}name/node_modules`;
    const warning = `warn${LS}line${PS}tail`;
    const plan = {
      roots: [root],
      exclude: [],
      include: [],
      policy: { releaseSuspects: false },
      entries: [
        {
          target,
          project: `/w${LS}root/app${PS}name`,
          root,
          entryKind: 'dir',
          action: 'delete',
          source: { kind: 'preset', name: 'node' },
          kind: 'project',
          inBatch: true,
        },
      ],
      batch: [target],
      skipped: [],
      warnings: [],
      nameMatches: { exclude: [], include: [] },
    } as unknown as SweepPlan;

    const planJson = formatSweepPlanJson(plan, [warning]);
    expect(planJson).not.toContain(LS);
    expect(planJson).not.toContain(PS);
    expect(planJson).toContain('\\u2028');
    expect(planJson).toContain('\\u2029');
    const parsedPlan = JSON.parse(planJson) as {
      roots: string[];
      warnings: string[];
      entries: Array<{ target: string }>;
    };
    expect(parsedPlan.roots).toEqual([root]);
    expect(parsedPlan.warnings).toEqual([warning]);
    expect(parsedPlan.entries[0]?.target).toBe(target);

    const report = {
      status: 'executed',
      plan,
      entries: [{ ...plan.entries[0]!, outcome: { kind: 'removed' } }],
      releasedBytes: 4096,
      stale: [],
    } as unknown as SweepReport;
    const summary = {
      failed: 0,
      unprocessed: 0,
      aborted: false,
    } as unknown as SweepSummary;
    const runJson = formatSweepRunJson(report, summary, [warning]);
    expect(runJson).not.toContain(LS);
    expect(runJson).not.toContain(PS);
    const parsedRun = JSON.parse(runJson) as {
      entries: Array<{ target: string }>;
      warnings: string[];
    };
    expect(parsedRun.entries[0]?.target).toBe(target);
    expect(parsedRun.warnings).toEqual([warning]);

    const errJson = formatSweepErrorJson('X', `bad${LS}msg${PS}end`);
    expect(errJson).not.toContain(LS);
    expect(errJson).not.toContain(PS);
    expect(
      (JSON.parse(errJson) as { error: { message: string } }).error.message,
    ).toBe('bad msg end');
  });

  test('stringifyCliJson 直接转义并保持结构', () => {
    const out = stringifyCliJson({ text: `a${LS}b${PS}c` });
    expect(out).not.toContain(LS);
    expect(out).not.toContain(PS);
    expect(JSON.parse(out)).toEqual({ text: `a${LS}b${PS}c` });
  });
});

describe('P2 Win32 drive-relative 根拦截', () => {
  test('isAnyFilesystemRoot 与 checkRoots 拒绝 C: / C:foo', async () => {
    expect(isAnyFilesystemRoot('C:', 'win32')).toBe(true);
    expect(isAnyFilesystemRoot('C:foo', 'win32')).toBe(true);
    expect(isAnyFilesystemRoot('c:bar', 'win32')).toBe(true);
    expect(isAnyFilesystemRoot('C:\\', 'win32')).toBe(true);
    expect(isAnyFilesystemRoot('C:\\Users\\demo', 'win32')).toBe(false);
    expect(isAnyFilesystemRoot('/Users/demo/work', 'darwin')).toBe(false);

    const checked = await checkRoots(['C:', 'C:foo', '/Users/demo/work'], {
      rootExists: async () => true,
      rootIsDirectory: async () => true,
      firstSymlinkOnRoot: async () => null,
      platform: 'win32',
    });
    expect(checked.fsRoots).toEqual(['C:', 'C:foo']);
    expect(checked.missing).toEqual([]);
  });

  test('交互向导输入 C:foo 被拒并重问, 取消时零写盘', async () => {
    const answers: Array<string | null> = ['C:foo', null];
    const prints: string[] = [];
    const writes: string[] = [];
    let index = 0;
    const io: InitIO = {
      color: false,
      print: (line) => prints.push(line),
      ask: async () => {
        const value = answers[index] ?? null;
        index += 1;
        return value;
      },
      confirm: async () => false,
    };
    const result = await runInit({
      configPath: '/tmp/sweep-p2-drive-relative.json',
      configExists: async () => false,
      configIsDirectory: async () => false,
      rootExists: async () => true,
      rootIsDirectory: async () => true,
      firstSymlinkOnTarget: async () => null,
      firstSymlinkOnRoot: async () => null,
      writeFile: async (path) => {
        writes.push(path);
      },
      home: '/Users/demo',
      locale: 'en',
      io,
    });
    expect(result.state).toBe('cancelled');
    expect(writes).toEqual([]);
    expect(prints.join('\n')).toContain('Cannot use drive-relative path');
  });
});

/**
 * R20 `@iyowei/fan-cli` 契约加固回归 (`R20-B07`):
 * - 相邻双值旗标前置于 `--` 时 `update --pm --pm -- --json --lang en` 严格返回零中文合法 JSON;
 * - 重复 `--lang en --lang invalid --json` 与 `--lang en update --lang invalid --json` 继承英文;
 * - `fan lang <ANSI>` 零裸 `\x1b` 泄漏, `fan lang --help extra` 不重复用法后缀。
 */
import { describe, expect, test } from 'bun:test';

import { parseArgs } from './args.ts';
import { hasPreDashJson } from './cli-errors.ts';
import { runCli } from './cli.ts';

describe('R20 fan-cli 参数状态机、重复 --lang 与 ANSI 净化', () => {
  test('R20-B07: 相邻双值旗标与 --json/--lang 状态严格对齐且不穿透真实 --', async () => {
    const err1: string[] = [];
    const code1 = await runCli(
      ['update', '--pm', '--pm', '--', '--json', '--lang', 'en'],
      {
        env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
        out: () => {},
        err: (l) => err1.push(l),
      },
    );
    expect(code1).toBe(1);
    const body1 = JSON.parse(err1.join('\n')) as {
      ok: boolean;
      error: { message: string };
    };
    expect(body1.ok).toBe(false);
    expect(body1.error.message).not.toMatch(/[\u4e00-\u9fff]/);

    // 真实值后的 `--` 必须截断 `--json` 与 `--lang`
    expect(
      hasPreDashJson(['update', '--pm', 'bun', '--', '--json', '--lang', 'en']),
    ).toBe(false);
    const parsedRealDash = parseArgs(
      ['update', '--pm', 'bun', '--', '--json', '--lang', 'en'],
      'zh',
    );
    expect(parsedRealDash.ok).toBe(true);
    if (parsedRealDash.ok) {
      expect(parsedRealDash.options.json).toBe(false);
      expect(parsedRealDash.options.lang).toBeUndefined();
    }
  });

  test('R20-B07: 重复 --lang en ... --lang invalid --json 全链路零中文泄漏', async () => {
    for (const argv of [
      ['--lang', 'en', '--lang', 'invalid', '--json'],
      ['--lang', 'en', 'update', '--lang', 'invalid', '--json'],
    ]) {
      const errs: string[] = [];
      const code = await runCli(argv, {
        env: { CLIS_TEST_OS_LOCALE: 'zh-CN' },
        out: () => {},
        err: (l) => errs.push(l),
      });
      expect(code).toBe(1);
      const parsed = JSON.parse(errs.join('\n')) as {
        ok: boolean;
        error: { message: string };
      };
      expect(parsed.ok).toBe(false);
      expect(parsed.error.message).not.toMatch(/[\u4e00-\u9fff]/);
    }
  });

  test('R20-B07: fan lang 净化 ANSI 转义且 --help 多余参数不重复用法提示后缀', async () => {
    const ansiErrs: string[] = [];
    const c1 = await runCli(
      ['lang', '\u001b[31mINJECTED\u001b[0m', '--lang', 'en'],
      {
        env: { CLIS_TEST_OS_LOCALE: 'en' },
        out: () => {},
        err: (l) => ansiErrs.push(l),
      },
    );
    expect(c1).toBe(1);
    expect(ansiErrs.join('\n')).not.toContain('\u001b');

    const dupErrs: string[] = [];
    const c2 = await runCli(['lang', '--help', 'extra', '--lang', 'en'], {
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: () => {},
      err: (l) => dupErrs.push(l),
    });
    expect(c2).toBe(1);
    const matches = dupErrs.join('\n').match(/fan lang --help/g) ?? [];
    expect(matches.length).toBe(1);
  });
});

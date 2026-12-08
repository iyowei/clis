import { describe, expect, test } from 'bun:test';

import { runLangCommand } from './lang-command.ts';
import { stripLangArgs } from './resolve.ts';

describe('R21 cli-i18n 重复 --lang、非吞噬占位与 JSON 错误净化', () => {
  test('R21-B07: stripLangArgs 遇首个坏 --lang 不早退, 继续提取尾部有效 --lang en', () => {
    const cases: string[][] = [
      ['--lang', '--lang', '--json', '--lang', 'en'],
      ['--lang', '--', '--json', '--lang', 'en'],
      ['--lang', 'bogus', '--json', '--lang', 'en'],
      ['--lang=bogus', '--json', '--lang', 'en'],
      ['--lang', 'zh', '--lang', 'bogus', '--lang', 'en'],
      ['update', '--pm', '--lang', '--lang', '--', '--json', '--lang', 'en'],
    ];
    for (const argv of cases) {
      const res = stripLangArgs(argv, {
        fallbackLocale: 'zh',
        valueFlags: new Set(['--pm', '--registry']),
      });
      expect(res.lang).toBe('en');
      expect(res.error).toBeDefined();
      expect(/[\u4E00-\u9FFF]/.test(res.error ?? '')).toBe(false);
    }

    // 真实 -- 之后的 --lang en 仍不可被提前提取
    const afterRealDash = stripLangArgs(
      ['--lang', 'bogus', '--', '--lang', 'en'],
      {
        fallbackLocale: 'zh',
      },
    );
    expect(afterRealDash.lang).toBeUndefined();
    expect(afterRealDash.error).toContain('参数 --lang');
  });

  test('R21-B07: 前序值旗标紧跟 --lang en 产出 --lang=en 占位, 绝不吞掉紧随的真实 --', () => {
    const res = stripLangArgs(
      ['update', '--pm', '--lang', 'en', '--', '--json'],
      {
        fallbackLocale: 'zh',
        valueFlags: new Set(['--pm', '--registry']),
      },
    );
    expect(res.error).toBeUndefined();
    expect(res.lang).toBe('en');
    expect(res.argv).toEqual(['update', '--pm', '--lang=en', '--', '--json']);
  });

  test('R21-NB02: runLangCommand JSON 错误通道同样净化 ANSI/OSC 控制序列', () => {
    const errs: string[] = [];
    const code = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['--unknown-\u001b[31mRED\u001b[0m', '--json'],
      flag: 'en',
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: () => {},
      err: (line) => errs.push(line),
    });
    expect(code).toBe(1);
    expect(errs.length).toBe(1);
    const parsed = JSON.parse(errs[0]!) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(parsed.error.message).not.toContain('\u001b');
    expect(parsed.error.message).toContain('RED');
  });
});

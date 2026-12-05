/**
 * R20 `@iyowei/cli-i18n` 契约加固回归 (`R20-B07`):
 * - 相邻双值旗标前置于 `--` 时与有状态 JSON 预扫完全对齐;
 * - 重复 `--lang en --lang invalid` 报错继承前序有效语言并在返回值中保留 `lang`;
 * - `runLangCommand` 对所有通道的纯文本错误均剥离 ANSI 转义与控制字符。
 */
import { describe, expect, test } from 'bun:test';

import { runLangCommand, stripLangArgs } from './index.ts';

const VALUE_FLAGS = new Set(['--pm', '--registry', '--lang', '-c']);

describe('R20 cli-i18n 相邻值旗标、重复 --lang 与 ANSI 净化', () => {
  test('R20-B07: 相邻双值旗标前置于 -- 不提前截断后置 --lang, 且布尔旗标后 -- 严格截断', () => {
    const doubleSame = stripLangArgs(
      ['update', '--pm', '--pm', '--', '--json', '--lang', 'en'],
      { fallbackLocale: 'zh', valueFlags: VALUE_FLAGS },
    );
    expect(doubleSame.error).toBeUndefined();
    expect(doubleSame.lang).toBe('en');
    expect(doubleSame.argv).toEqual(['update', '--pm', '--pm', '--', '--json']);

    const doubleDiff = stripLangArgs(
      ['update', '--pm', '--registry', '--', '--json', '--lang', 'en'],
      { fallbackLocale: 'zh', valueFlags: VALUE_FLAGS },
    );
    expect(doubleDiff.error).toBeUndefined();
    expect(doubleDiff.lang).toBe('en');

    const withLangDash = stripLangArgs(
      ['update', '--pm', '--lang', '--', '--json', '--lang', 'en'],
      { fallbackLocale: 'zh', valueFlags: VALUE_FLAGS },
    );
    expect(withLangDash.error).toBeUndefined();
    expect(withLangDash.lang).toBe('en');

    // 值旗标后接布尔旗标 --check 再接 --: 此时 -- 为真实终止符, 后置 --lang en 不应被解析
    const afterBool = stripLangArgs(
      ['update', '--pm', '--check', '--', '--json', '--lang', 'en'],
      { fallbackLocale: 'zh', valueFlags: VALUE_FLAGS },
    );
    expect(afterBool.error).toBeUndefined();
    expect(afterBool.lang).toBeUndefined();
    expect(afterBool.argv).toEqual([
      'update',
      '--pm',
      '--check',
      '--',
      '--json',
      '--lang',
      'en',
    ]);
  });

  test('R20-B07: 重复 --lang en --lang invalid 报错继承英文且返回值保留 lang=en', () => {
    const invalid = stripLangArgs(['--lang', 'en', '--lang', 'invalid'], {
      fallbackLocale: 'zh',
    });
    expect(invalid.lang).toBe('en');
    expect(invalid.error).toContain('Invalid --lang value');
    expect(invalid.error).not.toMatch(/[\u4e00-\u9fff]/);

    const missing = stripLangArgs(['--lang', 'en', '--lang='], {
      fallbackLocale: 'zh',
    });
    expect(missing.lang).toBe('en');
    expect(missing.error).toContain('Option --lang requires a value');
    expect(missing.error).not.toMatch(/[\u4e00-\u9fff]/);
  });

  test('R20-B07: runLangCommand 即使注入自定义 err 回调也净化纯文本错误中的 ANSI ESC 序列', () => {
    const errs: string[] = [];
    const code = runLangCommand({
      toolName: 'demo',
      binName: 'demo',
      argv: ['\u001b[31mINJECTED\u001b[0m'],
      flag: 'en',
      env: { CLIS_TEST_OS_LOCALE: 'en' },
      out: () => {},
      err: (line) => errs.push(line),
    });
    expect(code).toBe(1);
    expect(errs.join('\n')).not.toContain('\u001b');
    expect(errs.join('\n')).toContain('INJECTED');
  });
});

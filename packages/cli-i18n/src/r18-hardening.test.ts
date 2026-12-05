import { describe, expect, test } from 'bun:test';

import { stripLangArgs } from './resolve.ts';

describe('R18 cli-i18n 值槽位 -- 不截断后置 --lang', () => {
  test('R18-NB12: 带值旗标后紧跟 -- 仍保留 -- 给解析器报缺值, 同时解析后置 --lang', () => {
    const res = stripLangArgs(['-c', '--', '--lang', 'en', '--json'], {
      fallbackLocale: 'zh',
      valueFlags: new Set(['-c']),
    });
    expect(res.error).toBeUndefined();
    expect(res.lang).toBe('en');
    expect(res.argv).toEqual(['-c', '--', '--json']);

    // 独立选项终止符 `--` 仍严格停止解析后置 `--lang`
    const standalone = stripLangArgs(['--', '--lang', 'en'], {
      fallbackLocale: 'zh',
      valueFlags: new Set(['-c']),
    });
    expect(standalone.lang).toBeUndefined();
    expect(standalone.argv).toEqual(['--', '--lang', 'en']);
  });
});

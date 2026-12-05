import { describe, expect, test } from 'bun:test';

import { tryHandleSubcommand } from './cli-helpers.ts';

describe('R19 create-clis 子命令值槽 -- 保护', () => {
  test('R19-NB01: lang --lang -- --json 触发 JSON 错误输出而非退化纯文本', async () => {
    const errors: { msg: string; code: string; json: boolean }[] = [];
    const rc = await tryHandleSubcommand({
      argv: ['lang', '--lang', '--', '--json'],
      baseLocale: 'en',
      entryMetaUrl: import.meta.url,
      emitErr: (msg, code, json) => {
        errors.push({ msg, code, json });
      },
    });
    expect(rc).toBe(1);
    expect(errors).toHaveLength(1);
    expect(errors[0]?.json).toBe(true);
  });
});

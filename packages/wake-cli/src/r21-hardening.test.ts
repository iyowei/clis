import { describe, expect, test } from 'bun:test';

import { runWakeCli } from './cli.ts';

describe('R21 wake-cli 参数状态机与 stderr 通道隔离', () => {
  test('R21-B07: wake update --pm --lang en -- --json 与重复 --lang 严格遵守 -- 屏障和英文契约', async () => {
    const outs: string[] = [];
    const errs: string[] = [];
    const code1 = await runWakeCli(
      ['update', '--pm', '--lang', 'en', '--', '--json'],
      {
        out: (l) => outs.push(l),
        err: (l) => errs.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
      },
    );
    expect(code1).toBe(1);
    expect(outs).toEqual([]);
    expect(errs.join('\n')).toContain('--pm');
    // 真实 -- 后的 --json 不应触发 JSON 错误输出
    expect(() => JSON.parse(errs.join('\n'))).toThrow();
    expect(/[\u4E00-\u9FFF]/.test(errs.join('\n'))).toBe(false);

    const errs2: string[] = [];
    const code2 = await runWakeCli(
      ['--lang', '--lang', '--json', '--lang', 'en'],
      {
        out: () => {},
        err: (l) => errs2.push(l),
        colorChannels: () => ({ stdout: false, stderr: false }),
      },
    );
    expect(code2).toBe(1);
    const parsed = JSON.parse(errs2.join('\n')) as {
      ok: boolean;
      error: { message: string };
    };
    expect(parsed.ok).toBe(false);
    expect(/[\u4E00-\u9FFF]/.test(parsed.error.message)).toBe(false);
  });

  test('R21-NB06: 仅注入 out 回调时不覆盖 runLangCommand 默认 stderr 着色前缀', async () => {
    const capturedStderr: string[] = [];
    const origWrite = process.stderr.write.bind(process.stderr);
    process.stderr.write = ((chunk: string | Uint8Array): boolean => {
      capturedStderr.push(
        typeof chunk === 'string' ? chunk : Buffer.from(chunk).toString('utf8'),
      );
      return true;
    }) as typeof process.stderr.write;
    try {
      const code = await runWakeCli(['lang', '--unknown-r21', '--lang', 'en'], {
        out: () => {},
        colorChannels: () => ({ stdout: true, stderr: true }),
      });
      expect(code).toBe(1);
      expect(capturedStderr.join('')).toContain('✗');
    } finally {
      process.stderr.write = origWrite;
    }
  });
});

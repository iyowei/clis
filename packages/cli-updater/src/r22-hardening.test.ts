/**
 * R22 `@iyowei/cli-updater` 终端转义/控制字符全通道净化回归 (`R22-B07`):
 * - `sanitizeText` 先剥除 7-bit/8-bit ANSI/OSC 序列再剥 BiDi 与 C0/C1;
 * - `runSelfUpdate` 遇含 ANSI/OSC 8 的未知参数在 `--json` 与文本下零 `[31m` 与零 OSC URL 残留;
 * - `runSelfUninstall` 遇含 `\r\n\x07\u202e\x9b` 的未知参数在 `--json` 下输出单行净化合法 JSON。
 */
import { describe, expect, test } from 'bun:test';

import { cleanMessage } from './registry.ts';
import { createUpdateUi, sanitizeText } from './ui.ts';
import { runSelfUninstall } from './uninstall.ts';
import { runSelfUpdate } from './update.ts';

describe('R22 cli-updater 控制字符与 ANSI/OSC 全通道净化 (R22-B07)', () => {
  test('sanitizeText 先剥 ANSI/OSC 再清 BiDi 与 C0/C1, 零残骸泄漏', () => {
    const raw =
      'err \x1b[31mRED\x1b[0m \x1b]8;;https://evil.example\x07CLICK\x1b]8;;\x07 \u009b33mC1\u009b0m \u202e\r\n\x07';
    const clean = sanitizeText(raw);
    expect(clean).toBe('err RED CLICK C1');
    expect(cleanMessage(raw)).toBe('err RED CLICK C1');
    const ui = createUpdateUi({ stdout: false, stderr: false }, 'en');
    expect(ui.warn(raw)).toBe('err RED CLICK C1');
    expect(ui.body(raw)).toBe('err RED CLICK C1');
    expect(clean).not.toContain('[31m');
    expect(clean).not.toContain('https://evil.example');
    expect(/\p{Cc}/u.test(clean)).toBe(false);
  });

  test('runSelfUpdate 与 runSelfUninstall 在 --json 错误路径零 ANSI 残骸与零控制字符/BiDi', async () => {
    const updErrs: string[] = [];
    const updCode = await runSelfUpdate({
      binName: 'sweep',
      toolName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        rawPackageRoot: '/tmp/sweep',
        packageRoot: '/tmp/sweep',
      },
      argv: [
        '--unknown=\x1b[31mRED\x1b[0m\x1b]8;;https://evil.example\x07LINK\x1b]8;;\x07',
      ],
      json: true,
      locale: 'en',
      io: { out: () => {}, err: (line) => updErrs.push(line) },
    });
    expect(updCode).toBe(1);
    expect(updErrs.length).toBe(1);
    const updParsed = JSON.parse(updErrs[0]!) as {
      ok: boolean;
      error: { message: string };
    };
    expect(updParsed.ok).toBe(false);
    expect(updParsed.error.message).not.toContain('[31m');
    expect(updParsed.error.message).not.toContain('https://evil.example');
    expect(/\p{Cc}/u.test(updParsed.error.message)).toBe(false);

    const unErrs: string[] = [];
    const unCode = await runSelfUninstall({
      binName: 'sweep',
      toolName: 'sweep',
      meta: {
        name: '@iyowei/sweep-cli',
        version: '1.0.0',
        isPrivate: false,
        rawPackageRoot: '/tmp/sweep',
        packageRoot: '/tmp/sweep',
      },
      argv: ['--unknown=bad\r\n\x07\u202e\u009b31mX'],
      json: true,
      locale: 'en',
      io: { out: () => {}, err: (line) => unErrs.push(line) },
    });
    expect(unCode).toBe(1);
    expect(unErrs.length).toBe(1);
    const unParsed = JSON.parse(unErrs[0]!) as {
      ok: boolean;
      error: { message: string };
    };
    expect(unParsed.ok).toBe(false);
    expect(unParsed.error.message).not.toContain('\r');
    expect(unParsed.error.message).not.toContain('\n');
    expect(unParsed.error.message).not.toContain('\x07');
    expect(unParsed.error.message).not.toContain('\u202e');
    expect(unParsed.error.message).not.toContain('31m');
    expect(/\p{Cc}/u.test(unParsed.error.message)).toBe(false);
  });
});

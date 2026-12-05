/**
 * R22 `@iyowei/cli-i18n` 与 `@iyowei/cli-tty` 8-bit C1/ANSI 净化、`--lang system` 优先级与子命令作用域回归 (`R22-B06`/`B07`/`NB05`)。
 */
import { describe, expect, test } from 'bun:test';

import { stripAnsi } from '@iyowei/cli-tty';

import {
  sanitizeCliText,
  scopeValueFlagsForSubcommand,
  stripLangArgs,
} from './index.ts';
import { sanitizeInline } from './lang-help.ts';

describe('R22 cli-i18n 语言回退、作用域值旗标与 C1/ANSI 净化', () => {
  test('R22-B06: stripLangArgs 尾随 --lang system 在有非法前置 --lang 时按 systemLocale 而非 CLIS_LANG 报错', () => {
    const resEnOs = stripLangArgs(['--lang', 'bad', '--lang', 'system'], {
      fallbackLocale: 'zh',
      systemLocale: 'en',
    });
    expect(resEnOs.lang).toBe('system');
    expect(resEnOs.error).toBeDefined();
    expect(resEnOs.error).toContain('Invalid --lang value');
    expect(/[\u4e00-\u9fff]/.test(resEnOs.error!)).toBe(false);

    const resZhOs = stripLangArgs(['--lang', 'bad', '--lang', 'system'], {
      fallbackLocale: 'en',
      systemLocale: 'zh',
    });
    expect(resZhOs.lang).toBe('system');
    expect(resZhOs.error).toContain('不支持');
  });

  test('R22-B07: stripAnsi 与 sanitizeCliText 彻底剥除 7-bit/8-bit C1 CSI/OSC 8、BiDi 与 C0/C1 控制字符', () => {
    const payload =
      '\x1b[31mRED\x1b[0m \x1b]8;;https://evil.test\x07LINK\x1b]8;;\x07 \u009b32mC1CSI\u009b0m \u009d8;;https://c1.evil\u009cC1OSC\u009d8;;\u009c \u202eBIDI\r\n\x07';
    const stripped = stripAnsi(payload);
    expect(stripped).not.toContain('31m');
    expect(stripped).not.toContain('32m');
    expect(stripped).not.toContain('https://evil.test');
    expect(stripped).not.toContain('https://c1.evil');

    const clean = sanitizeCliText(payload);
    expect(clean).toBe('RED LINK C1CSI C1OSC BIDI');
    expect(sanitizeInline(payload)).toBe('RED LINK C1CSI C1OSC BIDI');
    expect(/\p{Cc}/u.test(clean)).toBe(false);
    expect(/[\u202e\u200b]/.test(clean)).toBe(false);
  });

  test('R22-NB05: scopeValueFlagsForSubcommand 仅在 update/uninstall 子命令作用域纳入其专属值旗标', () => {
    const opts = {
      rootFlags: ['--config'],
      updateFlags: ['--pm', '--registry'],
      uninstallFlags: ['--pm'],
    };
    const rootSet = scopeValueFlagsForSubcommand(
      ['--pm', '--', '--json', '--lang', 'en'],
      opts,
    );
    expect(rootSet.has('--config')).toBe(true);
    expect(rootSet.has('--pm')).toBe(false);
    expect(rootSet.has('--registry')).toBe(false);

    const updSet = scopeValueFlagsForSubcommand(
      ['--lang', 'en', '--json', 'update', '--pm', '--'],
      opts,
    );
    expect(updSet.has('--pm')).toBe(true);
    expect(updSet.has('--registry')).toBe(true);
    expect(updSet.has('--config')).toBe(false);

    const unSet = scopeValueFlagsForSubcommand(
      ['--json', 'uninstall', '--pm', '--'],
      opts,
    );
    expect(unSet.has('--pm')).toBe(true);
    expect(unSet.has('--registry')).toBe(false);

    // R23-B02: lang 子命令作用域不包含根值旗标; 默认不跳过 -h/-V 进入 update/uninstall
    const langSet = scopeValueFlagsForSubcommand(
      ['lang', '--config', '--', '--json'],
      opts,
    );
    expect(langSet.has('--config')).toBe(false);
    expect(langSet.has('--lang')).toBe(true);

    const helpPrefixSet = scopeValueFlagsForSubcommand(
      ['-h', 'uninstall', '--pm', '--'],
      opts,
    );
    expect(helpPrefixSet.has('--pm')).toBe(false);
  });
});

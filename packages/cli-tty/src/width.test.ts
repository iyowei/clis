/**
 * `@iyowei/cli-tty` 显示列宽与折行单元测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  charWidth,
  countPhysicalLines,
  displayWidth,
  isFullWidthCodePoint,
  padEndDisplay,
  padStartDisplay,
  stripAnsi,
  truncateDisplay,
  wrapDisplay,
  wrapMultiline,
} from './index.ts';
import { isZeroWidthCodePoint } from './width.ts';

describe('stripAnsi', () => {
  test('剥离 CSI / SGR / OSC (BEL 与 ST) 与双字节转义序列', () => {
    expect(stripAnsi('\u001b[1;36mhello\u001b[0m')).toBe('hello');
    expect(stripAnsi('\u001b]0;window title\u0007body')).toBe('body');
    expect(
      stripAnsi('\u001b]8;;https://example.com\u001b\\link\u001b]8;;\u001b\\'),
    ).toBe('link');
    expect(stripAnsi('\u001b[2K\rplain')).toBe('\rplain');
    expect(stripAnsi('plain text')).toBe('plain text');
  });
});

describe('charWidth 与 displayWidth', () => {
  test('准确区分 ASCII、全角 CJK/韩文/全角符号、半角片假名、扩展 B 与宽 Emoji', () => {
    expect(charWidth('')).toBe(0);
    expect(charWidth('a')).toBe(1);
    expect(charWidth('ｱ')).toBe(1);
    expect(charWidth('ﾝ')).toBe(1);
    expect(charWidth('中')).toBe(2);
    expect(charWidth('Ａ')).toBe(2);
    expect(charWidth('한')).toBe(2);
    expect(charWidth('𠀀')).toBe(2);
    expect(charWidth('🚀')).toBe(2);
    expect(isFullWidthCodePoint(0x3000)).toBe(true);
    expect(isFullWidthCodePoint(0x0041)).toBe(false);

    expect(displayWidth('ASCII123')).toBe(8);
    expect(displayWidth('中文123')).toBe(7);
    expect(displayWidth('\u001b[32m中文\u001b[0m!')).toBe(5);
    expect(displayWidth('𠀀a')).toBe(3);
  });

  test('C0/C1 控制符、组合记号、ZWJ 与变体选择符按 0 列计', () => {
    for (let code = 0x20; code <= 0x7e; code += 1) {
      const ch = String.fromCharCode(code);
      expect(isZeroWidthCodePoint(ch, code)).toBe(false);
      expect(charWidth(ch)).toBe(1);
    }
    for (const ch of [
      '\u0007',
      '\u0085',
      '\u00ad',
      '\u0301',
      '\u200b',
      '\u200d',
      '\u202e',
      '\u2060',
      '\u20dd',
      '\ufe0f',
      '\ufeff',
    ]) {
      expect(charWidth(ch)).toBe(0);
      expect(isZeroWidthCodePoint(ch, ch.codePointAt(0)!)).toBe(true);
    }
    expect(displayWidth('cafe\u0301')).toBe(4);
    expect(displayWidth('🚀\ufe0fa')).toBe(3);
    expect(displayWidth('a\u200bb')).toBe(2);
  });
});

describe('padEndDisplay 与 padStartDisplay', () => {
  test('按可见宽度补白且不截断超宽文本', () => {
    expect(padEndDisplay('中文', 6)).toBe('中文  ');
    expect(padEndDisplay('\u001b[1m中文\u001b[0m', 6)).toBe(
      '\u001b[1m中文\u001b[0m  ',
    );
    expect(padEndDisplay('中文测试', 4)).toBe('中文测试');
    expect(padStartDisplay('12', 5)).toBe('   12');
    expect(padStartDisplay('中文', 6)).toBe('  中文');
    expect(padStartDisplay('中文测试', 4)).toBe('中文测试');
  });
});

describe('truncateDisplay', () => {
  test('按显示列宽安全裁剪并保留代理对完整性', () => {
    expect(truncateDisplay('hello', 10)).toBe('hello');
    expect(truncateDisplay('hello', 0)).toBe('');
    expect(truncateDisplay('hello', 1)).toBe('…');
    expect(truncateDisplay('abcdefghijk', 10)).toBe('abcdefghi…');
    expect(truncateDisplay('一二三四五', 5)).toBe('一二…');
    expect(truncateDisplay('🚀🎉🔥abc', 5)).toBe('🚀🎉…');
    expect(truncateDisplay('abcdef', 5, '..')).toBe('abc..');
    expect(truncateDisplay('abcdef', 1, '..')).toBe('');
    expect(truncateDisplay('abcdef', 2, '..')).toBe('..');
  });
});

describe('wrapDisplay / wrapMultiline / countPhysicalLines', () => {
  test('优先在空格、斜杠与逗号处折行且每行不超宽', () => {
    const wrapped = wrapDisplay(
      'max(350 x 4, 65536) / balanced slow-query',
      18,
    );
    expect(wrapped.length).toBeGreaterThanOrEqual(2);
    expect(wrapped.every((line) => displayWidth(line) <= 18)).toBe(true);

    expect(wrapDisplay('short', 20)).toEqual(['short']);
    expect(wrapDisplay('abcdefghij', 4)).toEqual(['abc…']);
    expect(wrapDisplay('一二三四五六', 5)).toEqual(['一二', '三四', '五六']);
  });

  test('wrapMultiline 按行拆分后分别折行, countPhysicalLines 准确计算物理行数', () => {
    expect(wrapMultiline('alpha beta\r\ngamma', 6)).toEqual([
      'alpha',
      'beta',
      'gamma',
    ]);
    expect(countPhysicalLines(['short', '123456789012', ''], 10)).toBe(4);
    expect(countPhysicalLines(['\u001b[36m中文测试测试\u001b[0m'], 6)).toBe(2);
  });
});

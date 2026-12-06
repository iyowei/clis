import { describe, expect, test } from 'bun:test';

import { helpText } from './help.ts';
import { displayWidth } from './render-primitives.ts';

const ESC = String.fromCharCode(0x1b);
const ANSI_RE = new RegExp(`${ESC}\\[[0-9;]*m`);
const CJK_RE = /[\u4e00-\u9fff]/;

describe('@iyowei/doze-cli 帮助页宽度与双语契约', () => {
  test('中英文无色帮助页严格 <= 80 显示列, 英文零 CJK, 含退出码分区', () => {
    for (const locale of ['zh', 'en'] as const) {
      const text = helpText('0.1.0', false, locale);
      expect(ANSI_RE.test(text)).toBe(false);
      expect(text).toContain('--json');
      expect(text).toContain(locale === 'zh' ? '退出码' : 'Exit Codes');
      if (locale === 'en') {
        expect(CJK_RE.test(text)).toBe(false);
      }
      for (const line of text.split('\n')) {
        if (/^\s+https?:\/\//.test(line)) continue;
        expect(
          displayWidth(line),
          `[${locale}] line > 80: ${line}`,
        ).toBeLessThanOrEqual(80);
      }
    }
  });
});

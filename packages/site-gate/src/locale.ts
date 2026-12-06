/**
 * `@iyowei/site-gate` 零依赖原生双语原语与强终端/控制序列净化 (对齐 ADR 0031)。
 * 剥离 7-bit ESC (CSI / OSC / DCS / APC / PM / SOS)、8-bit C1 控制序列与双向文本覆写符。
 */

export type SiteGateLocale = 'zh' | 'en';

/** 规范化语言标记, 缺省回退中文 */
export function pickLocale(locale?: SiteGateLocale): SiteGateLocale {
  return locale === 'en' ? 'en' : 'zh';
}

/** 轻量双语文本选择 */
export function sgT(
  locale: SiteGateLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

const ESC = String.fromCharCode(0x1b);
const CSI_7_RE = new RegExp(`${ESC}\\[[0-9;?]*[ -/]*[@-~]`, 'g');
const CSI_8_RE = new RegExp('\\u009b[0-9;?]*[ -/]*[@-~]', 'g');
const OSC_RE = new RegExp(
  `(?:${ESC}\\]|\\u009d)[^\\u0007\\u001b\\u009c]*(?:\\u0007|${ESC}\\\\|\\u009c)?`,
  'g',
);
const STRING_SEQ_RE = new RegExp(
  `(?:${ESC}[PX^_]|[\\u0090\\u0098\\u009e\\u009f])[^\\u001b\\u009c]*(?:${ESC}\\\\|\\u009c)?`,
  'g',
);
const ESC_TWO_BYTE_RE = new RegExp(`${ESC}[ -/]*[0-~]`, 'g');
const BIDI_RE = /[\u202a-\u202e\u2066-\u2069]/g;

function hasControlOrBidi(input: string): boolean {
  for (let i = 0; i < input.length; i += 1) {
    const c = input.charCodeAt(i);
    if (
      c <= 0x1f ||
      (c >= 0x7f && c <= 0x9f) ||
      (c >= 0x202a && c <= 0x202e) ||
      (c >= 0x2066 && c <= 0x2069)
    ) {
      return true;
    }
  }
  return false;
}

/**
 * 剥离 ANSI/OSC/DCS/APC/PM/SOS、8-bit C1 控制序列、不可见控制字符与 Bidi 覆写符,
 * 防止恶意站点响应头/页面日志注入终端转义或欺骗输出 (纯可见文本走零分配快路径)。
 */
export function sanitizeLine(input: string): string {
  if (!hasControlOrBidi(input)) return input.trim();
  return input
    .replace(OSC_RE, '')
    .replace(STRING_SEQ_RE, '')
    .replace(CSI_7_RE, '')
    .replace(CSI_8_RE, '')
    .replace(ESC_TWO_BYTE_RE, '')
    .replace(BIDI_RE, '')
    .replace(/[\r\n\t]+/g, ' ')
    .replace(/\p{Cc}/gu, '')
    .trim();
}

/**
 * `@iyowei/site-gate` 零依赖原生双语原语与安全单行文本净化 (对齐 ADR 0031)。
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
const CSI_RE = new RegExp(`${ESC}\\[[0-9;?]*[ -/]*[@-~]`, 'g');
const OSC_RE = new RegExp(
  `${ESC}\\][^\\u0007\\u001b]*(?:\\u0007|${ESC}\\\\)`,
  'g',
);

const HAS_CONTROL_RE = /\p{Cc}/u;

/** 剥离 ANSI 转义序列与不可见控制字符, 防止终端或 JSON 日志注入 (纯可见文本走零替换快路径) */
export function sanitizeLine(input: string): string {
  if (!HAS_CONTROL_RE.test(input)) return input.trim();
  return input
    .replace(OSC_RE, '')
    .replace(CSI_RE, '')
    .replace(/[\r\n\t]+/g, ' ')
    .replace(/\p{Cc}/gu, '')
    .trim();
}

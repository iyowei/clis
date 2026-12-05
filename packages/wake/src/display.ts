/**
 * 终端行级输出消毒助手 (OF-14): 剥除来自主机名、配置或远端 stderr 的 7/8-bit ANSI/OSC、BiDi 与 C0/C1 字符, 防欺骗与换行注入。
 */

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const C1_CSI = String.fromCharCode(0x9b);
const C1_ST = String.fromCharCode(0x9c);
const C1_OSC = String.fromCharCode(0x9d);
const ANSI_RE = new RegExp(
  `${ESC}(?:\\[[0-?]*[ -/]*[@-~]|\\][^${BEL}${ESC}${C1_ST}]*(?:${BEL}|${ESC}\\\\|${C1_ST})|[@-Z\\\\-_])|${C1_CSI}[0-?]*[ -/]*[@-~]|${C1_OSC}[^${BEL}${ESC}${C1_ST}]*(?:${BEL}|${ESC}\\\\|${C1_ST})`,
  'g',
);
const BIDI_ZERO_WIDTH_RE = /[\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g;
const CTRL_RE = /\p{Cc}/gu;

/** 单行外部文本消毒 (剥离 7/8-bit ANSI/OSC、BiDi 与控制字符并折叠空白) */
export function sanitizeLine(raw: string): string {
  return raw
    .replace(ANSI_RE, '')
    .replace(BIDI_ZERO_WIDTH_RE, '')
    .replace(CTRL_RE, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

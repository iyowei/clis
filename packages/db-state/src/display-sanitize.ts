/**
 * 终端展示字段控制序列净化原语 (剥除 ANSI/OSC/C1/BiDi 与 C0 控制字符, 防终端注入)。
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
const CTRL_OR_BIDI_RE = /[\p{Cc}\p{Cf}\p{Cs}\u2028\u2029]/u;

/** 判断字符串是否不含任何控制/格式/BiDi 字符 (供锁文件严格校验) */
export function isSafeDisplayString(raw: unknown, maxLen = 512): raw is string {
  return (
    typeof raw === 'string' &&
    raw.trim() !== '' &&
    raw.length <= maxLen &&
    !CTRL_OR_BIDI_RE.test(raw)
  );
}

/** 剥除 ANSI/OSC/BiDi/C0 控制序列并压扁为单行展示文本 */
export function sanitizeDisplayField(raw: string, maxLen = 512): string {
  const cleaned = raw
    .replace(ANSI_RE, '')
    .replace(BIDI_ZERO_WIDTH_RE, '')
    .replace(/[\p{Cc}\p{Cf}]+/gu, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (cleaned.length <= maxLen) return cleaned;
  return `${cleaned.slice(0, Math.max(0, maxLen - 1)).trimEnd()}…`;
}

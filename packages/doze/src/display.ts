/**
 * `@iyowei/doze` 终端与远端回执单行输出净化原语 (零外部依赖, 防 ANSI/OSC 控制序列污染)。
 */

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const OSC_RE = new RegExp(
  `${ESC}\\][^${BEL}${ESC}]*(?:${BEL}|${ESC}\\\\)`,
  'g',
);
const CSI_RE = new RegExp(`${ESC}\\[[0-9;?]*[ -/]*[@-~]`, 'g');
const CTRL_RE = /[\p{Cc}\p{Cf}]+/gu;

/** 剥离 ANSI/OSC/控制字符并压缩为单行安全文本 (供错误原因、阻塞进程与终端输出共用) */
export function sanitizeLine(raw: string, maxLen = 180): string {
  const cleaned = raw
    .replace(OSC_RE, '')
    .replace(CSI_RE, '')
    .replace(CTRL_RE, ' ')
    .replace(/\s+/g, ' ')
    .trim();
  if (cleaned.length <= maxLen) return cleaned;
  return `${cleaned.slice(0, Math.max(0, maxLen - 1)).trimEnd()}…`;
}

/**
 * 零依赖终端可见列宽测量、ANSI 转义剥离、定宽对齐、安全裁剪与折行原语 (100% 纯函数, 零宿主 I/O)。
 */

const ESC = String.fromCharCode(0x1b);
const BEL = String.fromCharCode(0x07);
const C1_CSI = String.fromCharCode(0x9b);
const C1_ST = String.fromCharCode(0x9c);
const C1_OSC = String.fromCharCode(0x9d);

/** 匹配 7-bit 与 8-bit C1 ANSI CSI (含 SGR) / OSC (BEL、ESC\ 或 C1 ST 终止) / 双字节转义序列 */
const ANSI_ESCAPE_RE = new RegExp(
  `${ESC}(?:\\[[0-?]*[ -/]*[@-~]|\\][^${BEL}${ESC}${C1_ST}]*(?:${BEL}|${ESC}\\\\|${C1_ST})|[@-Z\\\\-_])|${C1_CSI}[0-?]*[ -/]*[@-~]|${C1_OSC}[^${BEL}${ESC}${C1_ST}]*(?:${BEL}|${ESC}\\\\|${C1_ST})`,
  'g',
);

/** 零宽组合标记、包围标记与格式控制符 (Unicode Mn / Me / Cf) */
const ZERO_WIDTH_UNICODE_RE = /[\p{Mn}\p{Me}\p{Cf}]/u;

/** 折行优先断点字符 (空格、路径分隔符与逗号) */
const BREAK_CHARS = new Set([' ', '/', ',']);

/** 剥除字符串中的全部 ANSI CSI / OSC / 双字节转义序列 */
export function stripAnsi(text: string): string {
  return text.replace(ANSI_ESCAPE_RE, '');
}

/** 判定单个码点是否占用 0 列终端宽度 (C0/C1、软连字符、零宽控制符、变体选择符与组合标记) */
export function isZeroWidthCodePoint(ch: string, code: number): boolean {
  // 可打印 ASCII 快路径: 避免对每帧文本触发 Unicode 属性正则
  if (code >= 0x20 && code <= 0x7e) return false;
  return (
    code < 32 ||
    (code >= 0x7f && code <= 0x9f) ||
    code === 0x00ad ||
    code === 0x2060 ||
    code === 0xfeff ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0xfe00 && code <= 0xfe0f) ||
    (code >= 0xe0100 && code <= 0xe01ef) ||
    ZERO_WIDTH_UNICODE_RE.test(ch)
  );
}

/** 判定单个码点是否占用 2 列终端宽度 (东亚全角、CJK 扩展 B+、韩文与常见宽 Emoji) */
export function isFullWidthCodePoint(code: number): boolean {
  return (
    code === 0x3000 ||
    (code >= 0x1100 && code <= 0x115f) ||
    (code >= 0x2329 && code <= 0x232a) ||
    (code >= 0x2e80 && code <= 0xa4cf) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe10 && code <= 0xfe19) ||
    (code >= 0xfe30 && code <= 0xfe6f) ||
    (code >= 0xff01 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x1f300 && code <= 0x1faff) ||
    (code >= 0x20000 && code <= 0x2fffd) ||
    (code >= 0x30000 && code <= 0x3fffd)
  );
}

/** 计算单个 Unicode 字符 (单码点) 的终端可见列宽 (`0` / `1` / `2`) */
export function charWidth(ch: string): number {
  if (ch === '') return 0;
  const code = ch.codePointAt(0) ?? 0;
  if (isZeroWidthCodePoint(ch, code)) return 0;
  return isFullWidthCodePoint(code) ? 2 : 1;
}

/** 计算剥除 ANSI 转义后的终端可见显示列宽 */
export function displayWidth(text: string): number {
  const plain = stripAnsi(text);
  let width = 0;
  for (const ch of plain) {
    width += charWidth(ch);
  }
  return width;
}

/** 按终端真实显示列宽右侧补齐空格 */
export function padEndDisplay(text: string, targetWidth: number): string {
  const diff = targetWidth - displayWidth(text);
  return diff > 0 ? `${text}${' '.repeat(diff)}` : text;
}

/** 按终端真实显示列宽左侧补齐空格 */
export function padStartDisplay(text: string, targetWidth: number): string {
  const diff = targetWidth - displayWidth(text);
  return diff > 0 ? `${' '.repeat(diff)}${text}` : text;
}

/** 按终端显示宽度安全裁剪纯文本并在发生裁剪时补省略号 (按完整码点切分, 绝不撕裂代理对) */
export function truncateDisplay(
  text: string,
  maxWidth: number,
  ellipsis = '…',
): string {
  if (maxWidth <= 0) return '';
  if (displayWidth(text) <= maxWidth) return text;
  const ellipsisWidth = displayWidth(ellipsis);
  if (maxWidth <= ellipsisWidth) {
    return ellipsisWidth === maxWidth ? ellipsis : '';
  }
  const budget = maxWidth - ellipsisWidth;
  let out = '';
  let width = 0;
  for (const ch of text) {
    const cw = charWidth(ch);
    if (width + cw > budget) break;
    out += ch;
    width += cw;
  }
  return `${out}${ellipsis}`;
}

interface LineScanResult {
  end: number;
  lastBreak: number;
}

function scanLineSegment(
  chars: readonly string[],
  start: number,
  maxWidth: number,
): LineScanResult {
  let width = 0;
  let end = start;
  let lastBreak = -1;
  while (end < chars.length) {
    const ch = chars[end]!;
    const cw = charWidth(ch);
    if (width + cw > maxWidth) {
      if (end === start) end += 1;
      break;
    }
    width += cw;
    if (BREAK_CHARS.has(ch)) {
      lastBreak = end;
    }
    end += 1;
  }
  return { end, lastBreak };
}

/** 按显示宽度优先在空格、逗号或路径分隔符处折行, 避免英文单词与路径被腰斩 */
export function wrapDisplay(text: string, maxWidth: number): string[] {
  if (maxWidth <= 4) return [truncateDisplay(text, Math.max(1, maxWidth))];
  if (displayWidth(text) <= maxWidth) return [text];

  const chars = [...text];
  const lines: string[] = [];
  let start = 0;

  while (start < chars.length) {
    const { end, lastBreak } = scanLineSegment(chars, start, maxWidth);
    if (end >= chars.length) {
      lines.push(chars.slice(start).join('').trimEnd());
      break;
    }
    if (lastBreak > start) {
      const slice = chars
        .slice(start, lastBreak + 1)
        .join('')
        .trimEnd();
      lines.push(slice || chars.slice(start, end).join(''));
      start = lastBreak + 1;
      while (start < chars.length && chars[start] === ' ') {
        start += 1;
      }
    } else {
      lines.push(chars.slice(start, end).join(''));
      start = end;
    }
  }

  return lines.length > 0 ? lines : [''];
}

/** 先按换行符分段, 再对每段按显示宽度安全折行 */
export function wrapMultiline(text: string, maxWidth: number): string[] {
  const segments = text.split(/\r?\n/);
  const lines: string[] = [];
  for (const seg of segments) {
    lines.push(...wrapDisplay(seg, maxWidth));
  }
  return lines.length > 0 ? lines : [''];
}

/** 统计一组输出行在给定终端列宽下实际占用的物理终端行数 (含软折行) */
export function countPhysicalLines(
  lines: readonly string[],
  termCols: number,
): number {
  const cols = Math.max(1, Math.floor(termCols));
  let total = 0;
  for (const line of lines) {
    const w = displayWidth(line);
    total += w === 0 ? 1 : Math.ceil(w / cols);
  }
  return total;
}

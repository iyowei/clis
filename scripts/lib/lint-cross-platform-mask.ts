/**
 * 跨平台测试超时扫描的词法屏蔽、游标与循环体原语:
 * - 文件级 UTF-16 原位空格化单/多行注释、字符串、多行/嵌套模板文本与正则字面量 (严格保持 1:1 UTF-16 列对齐);
 * - 提供平衡定界符扫描、`for` / `for await` / `while` / `do ... while` 循环体扫描、顶层数字常量采集与正则安全调用匹配器。
 */
export interface Cursor {
  line: number;
  col: number;
}

export interface SpanBounds {
  startLine: number;
  startCol: number;
  endLine: number;
  endCol: number;
}

export interface ScannedCall {
  startLine: number;
  endLine: number;
  openCol: number;
  endCol: number;
  codeBodyText: string;
  secondArgText: string;
  lastArgText: string;
}

interface MaskState {
  inBlockComment: boolean;
  inTemplateText: boolean;
  tplBraceStack: number[];
  prevNonSpace: string;
}

const REGEX_PREFIX_CHARS = new Set('([{,;:!?=&|^~+-*%<>');
const REGEX_PREFIX_KEYWORD_RE =
  /\b(?:return|case|throw|in|of|typeof|void|delete|await|yield)$/;
const TOP_CONST_NUM_RE =
  /^(?:export\s+)?const\s+([A-Za-z_$][\w$]*)\s*(?::\s*number\s*)?=\s*(\d[\d_]*)\s*;/;
const INNER_TIMEOUT_OPT_RE =
  /\b(?:timeout|timeoutMs)\s*:\s*(\d[\d_]*|[A-Za-z_$][\w$]*)\b/g;

export const escapeRegExp = (text: string): string =>
  text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

export const makeHelperCallRe = (name: string): RegExp =>
  new RegExp(
    `(?<![.\\w$])${escapeRegExp(name)}(?:\\s*<[^<>\\n]*>)?\\s*\\(`,
    'g',
  );

function blankRange(chars: string[], from: number, to: number): void {
  const limit = Math.min(to, chars.length);
  for (let m = from; m < limit; m += 1) chars[m] = ' ';
}

function consumeBlockComment(
  chars: string[],
  start: number,
  state: MaskState,
): number {
  for (let i = start; i < chars.length; i += 1) {
    if (chars[i] === '*' && chars[i + 1] === '/') {
      blankRange(chars, i, i + 2);
      state.inBlockComment = false;
      return i + 2;
    }
    chars[i] = ' ';
  }
  return chars.length;
}

function consumeTemplateText(
  chars: string[],
  start: number,
  state: MaskState,
): number {
  let i = start;
  while (i < chars.length) {
    const ch = chars[i]!;
    if (ch === '\\') {
      blankRange(chars, i, i + 2);
      i += 2;
    } else if (ch === '`') {
      state.inTemplateText = false;
      state.prevNonSpace = '`';
      return i + 1;
    } else if (ch === '$' && chars[i + 1] === '{') {
      blankRange(chars, i, i + 2);
      state.inTemplateText = false;
      state.tplBraceStack.push(0);
      state.prevNonSpace = '{';
      return i + 2;
    } else {
      chars[i] = ' ';
      i += 1;
    }
  }
  return chars.length;
}

function consumeQuotedString(chars: string[], start: number): number {
  const quote = chars[start]!;
  let i = start + 1;
  while (i < chars.length) {
    if (chars[i] === '\\') {
      blankRange(chars, i, i + 2);
      i += 2;
    } else if (chars[i] === quote) return i + 1;
    else {
      chars[i] = ' ';
      i += 1;
    }
  }
  return chars.length;
}

function findRegexEnd(chars: readonly string[], start: number): number {
  let j = start + 1;
  let inClass = false;
  while (j < chars.length) {
    const ch = chars[j]!;
    if (ch === '\\') {
      j += 2;
      continue;
    }
    if (ch === '[') inClass = true;
    else if (ch === ']') inClass = false;
    else if (ch === '/' && !inClass) return j;
    j += 1;
  }
  return -1;
}

function tryMaskRegex(
  line: string,
  chars: string[],
  i: number,
  state: MaskState,
): number {
  const canStartRegex =
    state.prevNonSpace === '' ||
    REGEX_PREFIX_CHARS.has(state.prevNonSpace) ||
    REGEX_PREFIX_KEYWORD_RE.test(line.slice(0, i).trimEnd());
  const end = canStartRegex ? findRegexEnd(chars, i) : -1;
  if (end === -1) return -1;
  blankRange(chars, i + 1, end);
  state.prevNonSpace = '/';
  return end + 1;
}

function stepTplBrace(
  ch: string,
  chars: string[],
  i: number,
  state: MaskState,
): boolean {
  const top = state.tplBraceStack.length - 1;
  if (top < 0) return false;
  if (ch === '{') {
    state.tplBraceStack[top] = state.tplBraceStack[top]! + 1;
    return false;
  }
  if (ch !== '}') return false;
  if (state.tplBraceStack[top] === 0) {
    state.tplBraceStack.pop();
    chars[i] = ' ';
    state.inTemplateText = true;
    return true;
  }
  state.tplBraceStack[top] = state.tplBraceStack[top]! - 1;
  return false;
}

function maskOneLine(line: string, state: MaskState): string {
  // 按 UTF-16 码元切分, 确保含 emoji 等代理对字符时仍与原行保持 1:1 列对齐
  const chars = line.split('');
  let i = 0;
  while (i < chars.length) {
    if (state.inBlockComment) {
      i = consumeBlockComment(chars, i, state);
      continue;
    }
    if (state.inTemplateText) {
      i = consumeTemplateText(chars, i, state);
      continue;
    }
    const ch = chars[i]!;
    if (ch === '/' && chars[i + 1] === '/') {
      blankRange(chars, i, chars.length);
      break;
    }
    if (ch === '/' && chars[i + 1] === '*') {
      blankRange(chars, i, i + 2);
      state.inBlockComment = true;
      i += 2;
      continue;
    }
    if (ch === "'" || ch === '"') {
      i = consumeQuotedString(chars, i);
      state.prevNonSpace = ch;
      continue;
    }
    if (ch === '`') {
      state.inTemplateText = true;
      i += 1;
      continue;
    }
    if (ch === '/') {
      const next = tryMaskRegex(line, chars, i, state);
      if (next !== -1) {
        i = next;
        continue;
      }
    }
    if (stepTplBrace(ch, chars, i, state)) {
      i += 1;
      continue;
    }
    if (!/\s/.test(ch)) state.prevNonSpace = ch;
    i += 1;
  }
  return chars.join('');
}

/** 文件级原位空格化注释、字符串、模板文本与正则字面量, 保留 `${...}` 代码与 1:1 UTF-16 列坐标 */
export function maskSourceKeepCols(lines: readonly string[]): string[] {
  const state: MaskState = {
    inBlockComment: false,
    inTemplateText: false,
    tplBraceStack: [],
    prevNonSpace: '',
  };
  return lines.map((line) => maskOneLine(line, state));
}

/** 单行便捷封装 (保持 1:1 UTF-16 列对齐) */
export const maskLiteralsKeepCols = (lineNoComment: string): string =>
  maskSourceKeepCols([lineNoComment])[0]!;

/** 采集文件顶层数字常量 (`const TIMEOUT_MS = 30_000;`), 供内外层超时常数解析 */
export function collectTopLevelNumericConsts(
  maskedLines: readonly string[],
): Map<string, number> {
  const map = new Map<string, number>();
  for (const line of maskedLines) {
    const m = line.match(TOP_CONST_NUM_RE);
    if (m === null) continue;
    const ms = Number(m[2]!.replaceAll('_', ''));
    if (Number.isFinite(ms)) map.set(m[1]!, ms);
  }
  return map;
}

export function findMaxInnerTimeoutMs(
  codeText: string,
  fileConsts: ReadonlyMap<string, number>,
): number {
  let maxMs = 0;
  for (const match of codeText.matchAll(INNER_TIMEOUT_OPT_RE)) {
    const raw = match[1]!;
    const ms = /^\d/.test(raw)
      ? Number(raw.replaceAll('_', ''))
      : (fileConsts.get(raw) ?? 0);
    if (Number.isFinite(ms) && ms > maxMs) maxMs = ms;
  }
  return maxMs;
}

export function skipWs(
  maskedLines: readonly string[],
  start: Cursor,
  maxLine: number,
): Cursor | null {
  const limit = Math.min(maxLine, maskedLines.length - 1);
  for (let l = start.line; l <= limit; l += 1) {
    const text = maskedLines[l]!;
    for (let c = l === start.line ? start.col : 0; c < text.length; c += 1) {
      if (!/\s/.test(text[c]!)) return { line: l, col: c };
    }
  }
  return null;
}

export function findMatchingClose(
  maskedLines: readonly string[],
  openCur: Cursor,
  pair: '()' | '{}' | '<>',
  maxLine: number,
): Cursor | null {
  const [openCh, closeCh] = [pair[0]!, pair[1]!];
  let depth = 0;
  const limit = Math.min(maxLine, maskedLines.length - 1);
  for (let l = openCur.line; l <= limit; l += 1) {
    const text = maskedLines[l]!;
    for (
      let c = l === openCur.line ? openCur.col : 0;
      c < text.length;
      c += 1
    ) {
      const ch = text[c]!;
      if (openCh === '<' && ch === '=' && text[c + 1] === '>') {
        c += 1;
        continue;
      }
      if (ch === openCh) depth += 1;
      else if (ch === closeCh) {
        depth -= 1;
        if (depth === 0) return { line: l, col: c + 1 };
      }
    }
  }
  return null;
}

export function sliceBounds(
  maskedLines: readonly string[],
  b: SpanBounds,
): string {
  const slice = maskedLines.slice(b.startLine, b.endLine + 1);
  slice[0] = slice[0]!.slice(b.startCol);
  const last = slice.length - 1;
  const endLim =
    b.startLine === b.endLine ? b.endCol - b.startCol : Math.max(0, b.endCol);
  slice[last] = slice[last]!.slice(0, Math.max(0, endLim));
  return slice.join('\n').replace(/,\s*$/, '').trim();
}

function readLoopBody(
  maskedLines: readonly string[],
  bodyStart: Cursor,
  endCur: Cursor,
  innerHelperLines: ReadonlySet<number>,
): string {
  let braceDepth = 0;
  let parenDepth = 0;
  let sawBrace = false;
  const chunks: string[] = [];
  for (let m = bodyStart.line; m <= endCur.line; m += 1) {
    if (innerHelperLines.has(m)) continue;
    const text = maskedLines[m]!;
    const slice = text.slice(
      m === bodyStart.line ? bodyStart.col : 0,
      m === endCur.line ? endCur.col : text.length,
    );
    chunks.push(slice);
    for (const ch of slice) {
      if (ch === '{') {
        braceDepth += 1;
        sawBrace = true;
      } else if (ch === '}') braceDepth -= 1;
      else if (ch === '(') parenDepth += 1;
      else if (ch === ')') parenDepth -= 1;
    }
    if (
      (sawBrace && braceDepth <= 0) ||
      (!sawBrace && parenDepth <= 0 && braceDepth <= 0 && slice.includes(';'))
    ) {
      break;
    }
  }
  return chunks.join('\n');
}

export function hasLoopInBounds(
  maskedLines: readonly string[],
  bounds: SpanBounds,
  innerHelperLines: ReadonlySet<number>,
  anySubprocRe: RegExp,
): boolean {
  const endCur: Cursor = { line: bounds.endLine, col: bounds.endCol };
  for (let l = bounds.startLine; l <= bounds.endLine; l += 1) {
    if (innerHelperLines.has(l)) continue;
    const text = maskedLines[l]!;
    const col0 = l === bounds.startLine ? bounds.startCol : 0;
    const segment = text.slice(
      col0,
      l === bounds.endLine ? bounds.endCol : text.length,
    );
    for (const loopMatch of segment.matchAll(
      /\b(?:for\s+(?:await\s+)?\(|while\s*\(|do\s*\{)/g,
    )) {
      const token = loopMatch[0];
      const absEnd = col0 + loopMatch.index! + token.length - 1;
      const bodyStart = token.endsWith('{')
        ? { line: l, col: absEnd }
        : findMatchingClose(
            maskedLines,
            { line: l, col: absEnd },
            '()',
            bounds.endLine,
          );
      if (bodyStart === null) continue;
      if (
        anySubprocRe.test(
          readLoopBody(maskedLines, bodyStart, endCur, innerHelperLines),
        )
      ) {
        return true;
      }
    }
  }
  return false;
}

/** 扫描测试体内的 for / for await / while / do-while 循环是否执行真实子进程 */
export const hasSubprocessInsideLoop = (
  maskedLines: readonly string[],
  call: ScannedCall,
  innerHelperLines: ReadonlySet<number>,
  anySubprocRe: RegExp,
): boolean =>
  hasLoopInBounds(
    maskedLines,
    {
      startLine: call.startLine,
      startCol: call.openCol,
      endLine: call.endLine,
      endCol: call.endCol,
    },
    innerHelperLines,
    anySubprocRe,
  );

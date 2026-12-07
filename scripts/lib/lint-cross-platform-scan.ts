/**
 * 跨平台测试超时扫描的辅助函数与循环结构分析原语 (由 `lint-cross-platform-hooks.ts` 调用):
 * - 精确识别同文件 `function` (含泛型) 与 `const`/`let` 箭头辅助函数, 计算 4 跳传递权重、循环标记与内层超时;
 * - 识别 `for` / `for await` / `while` / `do ... while` 循环体内的外部子进程调用。
 */
import {
  type Cursor,
  escapeRegExp,
  findMatchingClose,
  findMaxInnerTimeoutMs,
  hasLoopInBounds,
  makeHelperCallRe,
  skipWs,
  sliceBounds,
} from './lint-cross-platform-mask.ts';

export {
  hasSubprocessInsideLoop,
  maskLiteralsKeepCols,
  maskSourceKeepCols,
} from './lint-cross-platform-mask.ts';

export interface LocalHelperSpan {
  name: string;
  startLine: number;
  endLine: number;
  bodyStartLine: number;
  bodyStartCol: number;
  bodyText: string;
}

export interface HelperSummary {
  helpers: LocalHelperSpan[];
  weights: Map<string, number>;
  loopHelpers: Set<string>;
  innerTimeouts: Map<string, number>;
}

const TYPE_BRACE_PREFIX_CHARS = new Set(':|&<([,');
const FUNC_DECL_RE =
  /^\s*(?:export\s+)?(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\b/;
const CONST_DECL_RE = /^\s*(?:export\s+)?(?:const|let)\s+([A-Za-z_$][\w$]*)\b/;

function makeHelperSpan(
  maskedLines: readonly string[],
  name: string,
  startLine: number,
  bodyStart: Cursor,
  endCur: Cursor,
): LocalHelperSpan {
  return {
    name,
    startLine,
    endLine: endCur.line,
    bodyStartLine: bodyStart.line,
    bodyStartCol: bodyStart.col,
    bodyText: sliceBounds(maskedLines, {
      startLine: bodyStart.line,
      startCol: bodyStart.col,
      endLine: endCur.line,
      endCol: endCur.col,
    }),
  };
}

interface DelimDepth {
  paren: number;
  brace: number;
  bracket: number;
  angle: number;
}

function stepDelimDepth(ch: string, d: DelimDepth): void {
  if (ch === '(') d.paren += 1;
  else if (ch === ')') d.paren -= 1;
  else if (ch === '{') d.brace += 1;
  else if (ch === '}') d.brace -= 1;
  else if (ch === '[') d.bracket += 1;
  else if (ch === ']') d.bracket -= 1;
  else if (ch === '<') d.angle += 1;
  else if (ch === '>' && d.angle > 0) d.angle -= 1;
}

function scanBalancedTypeTo(
  maskedLines: readonly string[],
  colonCur: Cursor,
  target: 'eq' | 'arrow' | 'brace',
): Cursor | null {
  const d: DelimDepth = { paren: 0, brace: 0, bracket: 0, angle: 0 };
  let prevNonSpace = ':';
  const maxLine = Math.min(maskedLines.length - 1, colonCur.line + 20);
  for (let l = colonCur.line; l <= maxLine; l += 1) {
    const text = maskedLines[l]!;
    for (
      let c = l === colonCur.line ? colonCur.col + 1 : 0;
      c < text.length;
      c += 1
    ) {
      const ch = text[c]!;
      const atTop =
        d.paren === 0 && d.brace === 0 && d.bracket === 0 && d.angle === 0;
      if (ch === '=' && text[c + 1] === '>') {
        if (target === 'arrow' && atTop) return { line: l, col: c };
        prevNonSpace = '>';
        c += 1;
        continue;
      }
      if (atTop && ch === ';') return null;
      if (
        target === 'eq' &&
        atTop &&
        ch === '=' &&
        text[c + 1] !== '=' &&
        text[c - 1] !== '!'
      ) {
        return { line: l, col: c };
      }
      if (
        target === 'brace' &&
        atTop &&
        ch === '{' &&
        !TYPE_BRACE_PREFIX_CHARS.has(prevNonSpace)
      ) {
        return { line: l, col: c };
      }
      stepDelimDepth(ch, d);
      if (!/\s/.test(ch)) prevNonSpace = ch;
    }
  }
  return null;
}

function scanExprArrowEnd(
  maskedLines: readonly string[],
  startCur: Cursor,
): Cursor {
  const d: DelimDepth = { paren: 0, brace: 0, bracket: 0, angle: 0 };
  for (let l = startCur.line; l < maskedLines.length; l += 1) {
    const text = maskedLines[l]!;
    for (
      let c = l === startCur.line ? startCur.col : 0;
      c < text.length;
      c += 1
    ) {
      const ch = text[c]!;
      if (
        (ch === ')' && d.paren === 0) ||
        (ch === '}' && d.brace === 0) ||
        (ch === ']' && d.bracket === 0)
      ) {
        return { line: l, col: c };
      }
      if (ch === ';' && d.paren === 0 && d.brace === 0 && d.bracket === 0) {
        return { line: l, col: c + 1 };
      }
      stepDelimDepth(ch, d);
    }
  }
  const last = maskedLines.length - 1;
  return { line: last, col: (maskedLines[last] ?? '').length };
}

function skipOptGeneric(
  maskedLines: readonly string[],
  cur: Cursor | null,
): Cursor | null {
  if (cur === null || maskedLines[cur.line]![cur.col] !== '<') return cur;
  const after = findMatchingClose(maskedLines, cur, '<>', cur.line + 15);
  return after === null ? null : skipWs(maskedLines, after, after.line + 15);
}

function charAt(maskedLines: readonly string[], cur: Cursor): string {
  return maskedLines[cur.line]![cur.col] ?? '';
}

function parseFunctionHelper(
  maskedLines: readonly string[],
  startLine: number,
  name: string,
  afterNameCol: number,
): LocalHelperSpan | null {
  const start = skipWs(
    maskedLines,
    { line: startLine, col: afterNameCol },
    startLine + 15,
  );
  let cur = skipOptGeneric(maskedLines, start);
  if (cur === null || charAt(maskedLines, cur) !== '(') return null;
  cur = findMatchingClose(maskedLines, cur, '()', cur.line + 25);
  cur = cur === null ? null : skipWs(maskedLines, cur, cur.line + 15);
  if (cur !== null && charAt(maskedLines, cur) === ':') {
    cur = scanBalancedTypeTo(maskedLines, cur, 'brace');
  }
  if (cur === null || charAt(maskedLines, cur) !== '{') return null;
  const endCur = findMatchingClose(
    maskedLines,
    cur,
    '{}',
    maskedLines.length - 1,
  );
  return endCur === null
    ? null
    : makeHelperSpan(maskedLines, name, startLine, cur, endCur);
}

function locateArrowToken(
  maskedLines: readonly string[],
  start: Cursor,
): Cursor | null {
  const text = maskedLines[start.line]!;
  if (text[start.col] === '(') {
    const afterParams = findMatchingClose(
      maskedLines,
      start,
      '()',
      start.line + 25,
    );
    const afterWs =
      afterParams === null
        ? null
        : skipWs(maskedLines, afterParams, afterParams.line + 10);
    if (afterWs === null) return null;
    const ch = charAt(maskedLines, afterWs);
    if (ch === ':') return scanBalancedTypeTo(maskedLines, afterWs, 'arrow');
    return ch === '=' && maskedLines[afterWs.line]![afterWs.col + 1] === '>'
      ? afterWs
      : null;
  }
  const idMatch = text.slice(start.col).match(/^([A-Za-z_$][\w$]*)\s*=>/);
  return idMatch === null
    ? null
    : { line: start.line, col: start.col + idMatch[0].length - 2 };
}

function parseArrowHelper(
  maskedLines: readonly string[],
  startLine: number,
  name: string,
  afterNameCol: number,
): LocalHelperSpan | null {
  let cur = skipWs(
    maskedLines,
    { line: startLine, col: afterNameCol },
    startLine + 10,
  );
  if (cur !== null && charAt(maskedLines, cur) === ':') {
    cur = scanBalancedTypeTo(maskedLines, cur, 'eq');
  }
  if (cur === null) return null;
  const eqLine = maskedLines[cur.line]!;
  if (
    eqLine[cur.col] !== '=' ||
    eqLine[cur.col + 1] === '=' ||
    eqLine[cur.col + 1] === '>'
  ) {
    return null;
  }
  cur = skipWs(
    maskedLines,
    { line: cur.line, col: cur.col + 1 },
    cur.line + 10,
  );
  if (
    cur !== null &&
    /^async(?=\s|\(|<)/.test(maskedLines[cur.line]!.slice(cur.col))
  ) {
    cur = skipWs(
      maskedLines,
      { line: cur.line, col: cur.col + 5 },
      cur.line + 10,
    );
  }
  cur = skipOptGeneric(maskedLines, cur);
  const arrowCur = cur === null ? null : locateArrowToken(maskedLines, cur);
  if (arrowCur === null) return null;
  const bodyStart = skipWs(
    maskedLines,
    { line: arrowCur.line, col: arrowCur.col + 2 },
    arrowCur.line + 10,
  );
  if (bodyStart === null) return null;
  const endCur =
    charAt(maskedLines, bodyStart) === '{'
      ? findMatchingClose(maskedLines, bodyStart, '{}', maskedLines.length - 1)
      : scanExprArrowEnd(maskedLines, bodyStart);
  return endCur === null
    ? null
    : makeHelperSpan(maskedLines, name, startLine, bodyStart, endCur);
}

function propagateLoopHelpers(
  maskedLines: readonly string[],
  helpers: readonly LocalHelperSpan[],
  weights: ReadonlyMap<string, number>,
  helperCallRes: ReadonlyMap<string, RegExp>,
  directRe: RegExp,
): Set<string> {
  const weightedNames = [...weights.entries()]
    .filter(([, w]) => w > 0)
    .map(([name]) => `${escapeRegExp(name)}(?:\\s*<[^<>\\n]*>)?`);
  const helperLoopRe = new RegExp(
    `(?:${directRe.source}${weightedNames.length > 0 ? `|(?<![.\\w$])(?:${weightedNames.join('|')})\\s*\\(` : ''})`,
  );
  const emptySet = new Set<number>();
  const loopHelpers = new Set<string>();
  for (const h of helpers) {
    if ((weights.get(h.name) ?? 0) === 0) continue;
    const endCol = (maskedLines[h.endLine] ?? '').length;
    if (
      hasLoopInBounds(
        maskedLines,
        {
          startLine: h.bodyStartLine,
          startCol: h.bodyStartCol,
          endLine: h.endLine,
          endCol,
        },
        emptySet,
        helperLoopRe,
      )
    ) {
      loopHelpers.add(h.name);
    }
  }
  for (let pass = 0; pass < 4; pass += 1) {
    let changed = false;
    for (const h of helpers) {
      if (loopHelpers.has(h.name)) continue;
      for (const other of loopHelpers) {
        if (
          other !== h.name &&
          (h.bodyText.match(helperCallRes.get(other)!) ?? []).length > 0
        ) {
          loopHelpers.add(h.name);
          changed = true;
          break;
        }
      }
    }
    if (!changed) break;
  }
  return loopHelpers;
}

/** 扫描单份文件内的本地辅助函数及其传递子进程权重、循环调用标记与内层超时 (4 跳闭包) */
export function collectLocalSubprocessHelpers(
  maskedLines: readonly string[],
  directRe: RegExp,
  directNames: ReadonlySet<string>,
  fileConsts: ReadonlyMap<string, number>,
): HelperSummary {
  const helpers: LocalHelperSpan[] = [];
  for (let i = 0; i < maskedLines.length; i += 1) {
    const cl = maskedLines[i]!;
    if (cl.trim() === '') continue;
    const fnMatch = cl.match(FUNC_DECL_RE);
    const constMatch = fnMatch === null ? cl.match(CONST_DECL_RE) : null;
    const match = fnMatch ?? constMatch;
    if (match === null || directNames.has(match[1]!)) continue;
    const span =
      fnMatch !== null
        ? parseFunctionHelper(maskedLines, i, match[1]!, match[0].length)
        : parseArrowHelper(maskedLines, i, match[1]!, match[0].length);
    if (span !== null) helpers.push(span);
  }

  const weights = new Map<string, number>();
  const helperCallRes = new Map<string, RegExp>();
  const innerTimeouts = new Map<string, number>();
  for (const h of helpers) {
    const direct = (h.bodyText.match(directRe) ?? []).length;
    weights.set(h.name, Math.max(weights.get(h.name) ?? 0, direct));
    if (!helperCallRes.has(h.name))
      helperCallRes.set(h.name, makeHelperCallRe(h.name));
    if (direct > 0) {
      const ms = findMaxInnerTimeoutMs(h.bodyText, fileConsts);
      if (ms > (innerTimeouts.get(h.name) ?? 0)) innerTimeouts.set(h.name, ms);
    }
  }

  for (let pass = 0; pass < 4; pass += 1) {
    let changed = false;
    for (const h of helpers) {
      let total = (h.bodyText.match(directRe) ?? []).length;
      let maxMs = total > 0 ? findMaxInnerTimeoutMs(h.bodyText, fileConsts) : 0;
      for (const [other, w] of weights) {
        if (other === h.name || w === 0) continue;
        const cnt = (h.bodyText.match(helperCallRes.get(other)!) ?? []).length;
        if (cnt === 0) continue;
        total += cnt * w;
        const otherMs = innerTimeouts.get(other) ?? 0;
        if (otherMs > maxMs) maxMs = otherMs;
      }
      if (total > (weights.get(h.name) ?? 0)) {
        weights.set(h.name, total);
        changed = true;
      }
      if (maxMs > (innerTimeouts.get(h.name) ?? 0)) {
        innerTimeouts.set(h.name, maxMs);
        changed = true;
      }
    }
    if (!changed) break;
  }

  const loopHelpers = propagateLoopHelpers(
    maskedLines,
    helpers,
    weights,
    helperCallRes,
    directRe,
  );
  return { helpers, weights, loopHelpers, innerTimeouts };
}

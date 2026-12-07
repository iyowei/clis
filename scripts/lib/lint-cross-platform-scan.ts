/**
 * 跨平台测试超时扫描的词法与结构原语 (由 `lint-cross-platform-hooks.ts` 调用):
 * - 原位空格化单行字符串/正则字面量 (保持 1:1 列坐标对齐);
 * - 括号配平提取 `test(...)` / 钩子调用体与末参数;
 * - 收集同文件本地辅助函数的传递子进程调用权重 (4 跳闭包);
 * - 识别 `for`/`while` 循环体内的外部子进程调用。
 */
export interface ScannedCall {
  startLine: number;
  endLine: number;
  openCol: number;
  endCol: number;
  codeBodyText: string;
  lastArgText: string;
}

export interface LocalHelperSpan {
  name: string;
  startLine: number;
  endLine: number;
  bodyText: string;
}

export type IterateCodeLines = (
  lines: readonly string[],
  visit: (idx: number, raw: string) => void,
) => void;

const REGEX_PREFIX_CHARS = new Set('([{,;:!?=&|^~+-*%<>');
const REGEX_PREFIX_KEYWORD_RE =
  /\b(?:return|case|throw|in|of|typeof|void|delete|await|yield)$/;
const FUNC_DECL_RE =
  /^\s*(?:export\s+)?(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(/;
const CONST_ARROW_RE =
  /^\s*(?:export\s+)?const\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s+)?(?:\(|[A-Za-z_$][\w$]*\s*=>)/;

function findQuoteEnd(chars: readonly string[], start: number): number {
  const quote = chars[start]!;
  let j = start + 1;
  while (j < chars.length) {
    if (chars[j] === '\\') {
      j += 2;
      continue;
    }
    if (chars[j] === quote) return j;
    j += 1;
  }
  return -1;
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

function blankRange(chars: string[], from: number, to: number): void {
  for (let m = from; m < to; m += 1) chars[m] = ' ';
}

/**
 * 原位空格化单行字符串与正则字面量内部, 保持与原行 1:1 列坐标对齐
 * (避免正则内的 `\)` / `,` 或字符串内容破坏括号深度与列切片)。
 */
export function maskLiteralsKeepCols(lineNoComment: string): string {
  const chars = [...lineNoComment];
  let i = 0;
  let prevNonSpace = '';
  while (i < chars.length) {
    const ch = chars[i]!;
    if (ch === "'" || ch === '"' || ch === '`') {
      const end = findQuoteEnd(chars, i);
      if (end !== -1) {
        blankRange(chars, i + 1, end);
        i = end + 1;
        prevNonSpace = ch;
        continue;
      }
    } else if (ch === '/' && chars[i + 1] !== '/' && chars[i + 1] !== '*') {
      const canStartRegex =
        prevNonSpace === '' ||
        REGEX_PREFIX_CHARS.has(prevNonSpace) ||
        REGEX_PREFIX_KEYWORD_RE.test(lineNoComment.slice(0, i).trimEnd());
      const end = canStartRegex ? findRegexEnd(chars, i) : -1;
      if (end !== -1) {
        blankRange(chars, i + 1, end);
        i = end + 1;
        prevNonSpace = '/';
        continue;
      }
    }
    if (!/\s/.test(ch)) prevNonSpace = ch;
    i += 1;
  }
  return chars.join('');
}

function sliceBetween(
  lines: readonly string[],
  startLine: number,
  startCol: number,
  endLine: number,
  endCol: number,
  stripLineComment: (line: string) => string,
): string {
  const slice = lines.slice(startLine, endLine + 1);
  slice[0] = slice[0]!.slice(startCol);
  const last = slice.length - 1;
  const trimmedEnd =
    startLine === endLine ? endCol - startCol : Math.max(0, endCol);
  slice[last] = slice[last]!.slice(0, Math.max(0, trimmedEnd));
  return slice
    .map((line) => stripLineComment(line))
    .join('\n')
    .replace(/,\s*$/, '')
    .trim();
}

function findLastNonEmptyArg(
  lines: readonly string[],
  commas: ReadonlyArray<{ line: number; col: number }>,
  closeLine: number,
  closeCol: number,
  stripLineComment: (line: string) => string,
): string {
  // 跳过 Prettier 尾逗号 `, )` 造成的末尾空切片, 确保准确提取 timeout 参数
  for (let idx = commas.length - 1; idx >= 0; idx -= 1) {
    const start = commas[idx]!;
    const endLine =
      idx === commas.length - 1 ? closeLine : commas[idx + 1]!.line;
    const endCol = idx === commas.length - 1 ? closeCol : commas[idx + 1]!.col;
    const text = sliceBetween(
      lines,
      start.line,
      start.col + 1,
      endLine,
      endCol,
      stripLineComment,
    );
    if (text !== '') return text;
  }
  return '';
}

/** 扫描从 `(startIdx, openCol)` 开始的平衡括号调用, 提取完整代码体与最后一个非空参数 */
export function scanCall(
  lines: readonly string[],
  maskedLines: readonly string[],
  startIdx: number,
  openCol: number,
  stripLineComment: (line: string) => string,
): ScannedCall {
  let depth = 0;
  const commas: Array<{ line: number; col: number }> = [];
  const codeParts: string[] = [];

  for (let j = startIdx; j < lines.length; j += 1) {
    const clean = maskedLines[j]!;
    const colStart = j === startIdx ? openCol : 0;
    codeParts.push(clean.slice(colStart));
    for (let k = colStart; k < clean.length; k += 1) {
      const ch = clean[k]!;
      if (ch === '(') depth += 1;
      else if (ch === ',' && depth === 1) commas.push({ line: j, col: k });
      else if (ch === ')') {
        depth -= 1;
        if (depth === 0) {
          codeParts[codeParts.length - 1] = clean.slice(colStart, k + 1);
          return {
            startLine: startIdx,
            endLine: j,
            openCol,
            endCol: k,
            codeBodyText: codeParts.join('\n'),
            lastArgText: findLastNonEmptyArg(
              lines,
              commas,
              j,
              k,
              stripLineComment,
            ),
          };
        }
      }
    }
  }
  return {
    startLine: startIdx,
    endLine: lines.length - 1,
    openCol,
    endCol: (lines[lines.length - 1] ?? '').length,
    codeBodyText: codeParts.join('\n'),
    lastArgText: '',
  };
}

const TYPE_BRACE_PREFIX_CHARS = new Set(':|&<([,');

function scanHelperEnd(
  maskedLines: readonly string[],
  startLine: number,
  isArrow: boolean,
): { endLine: number; bodyText: string } {
  let braceDepth = 0;
  let parenDepth = 0;
  let sawParamOpen = false;
  let sawParamClose = isArrow;
  let inReturnType = false;
  let sawBodyBrace = false;
  let sawArrow = !isArrow;
  let prevNonSpace = '';
  let endLine = startLine;
  const bodyLines: string[] = [];

  for (let j = startLine; j < maskedLines.length; j += 1) {
    const cur = maskedLines[j]!;
    bodyLines.push(cur);
    for (let k = 0; k < cur.length; k += 1) {
      const ch = cur[k]!;
      if (
        !sawArrow &&
        parenDepth === 0 &&
        braceDepth === 0 &&
        ch === '=' &&
        cur[k + 1] === '>'
      ) {
        sawArrow = true;
        prevNonSpace = '>';
        k += 1;
        continue;
      }
      if (ch === '(') {
        parenDepth += 1;
        sawParamOpen = true;
      } else if (ch === ')') {
        parenDepth -= 1;
        if (sawParamOpen && parenDepth === 0) sawParamClose = true;
      } else if (
        !isArrow &&
        sawParamClose &&
        !sawBodyBrace &&
        parenDepth === 0 &&
        braceDepth === 0 &&
        ch === ':'
      ) {
        inReturnType = true;
      } else if (ch === '{') {
        const isTypeBrace =
          inReturnType && TYPE_BRACE_PREFIX_CHARS.has(prevNonSpace);
        if (
          !sawBodyBrace &&
          sawArrow &&
          sawParamClose &&
          parenDepth === 0 &&
          braceDepth === 0 &&
          !isTypeBrace
        ) {
          inReturnType = false;
          sawBodyBrace = true;
        }
        braceDepth += 1;
      } else if (ch === '}') {
        braceDepth -= 1;
      }
      if (!/\s/.test(ch)) prevNonSpace = ch;
    }
    endLine = j;
    if (sawBodyBrace && braceDepth <= 0) break;
    if (
      !sawBodyBrace &&
      sawArrow &&
      parenDepth <= 0 &&
      braceDepth <= 0 &&
      cur.trimEnd().endsWith(';')
    ) {
      break;
    }
  }
  return { endLine, bodyText: bodyLines.join('\n') };
}

/** 扫描单份文件内的本地辅助函数及其传递子进程调用权重 (支持 4 跳闭包) */
export function collectLocalSubprocessHelpers(
  lines: readonly string[],
  maskedLines: readonly string[],
  iterateCodeLines: IterateCodeLines,
  directRe: RegExp,
  directNames: ReadonlySet<string>,
): { helpers: LocalHelperSpan[]; weights: Map<string, number> } {
  const helpers: LocalHelperSpan[] = [];
  iterateCodeLines(lines, (i) => {
    const cl = maskedLines[i]!;
    const fnMatch = cl.match(FUNC_DECL_RE);
    const arrowMatch = fnMatch === null ? cl.match(CONST_ARROW_RE) : null;
    const match = fnMatch ?? arrowMatch;
    if (match === null) return;
    const name = match[1]!;
    if (directNames.has(name)) return;
    const isArrow = arrowMatch !== null;
    if (isArrow) {
      const lookahead = maskedLines
        .slice(i, Math.min(maskedLines.length, i + 8))
        .join('\n');
      if (!lookahead.includes('=>')) return;
    }
    const { endLine, bodyText } = scanHelperEnd(maskedLines, i, isArrow);
    helpers.push({ name, startLine: i, endLine, bodyText });
  });

  const weights = new Map<string, number>();
  const helperCallRes = new Map<string, RegExp>();
  for (const h of helpers) {
    const direct = (h.bodyText.match(directRe) ?? []).length;
    weights.set(h.name, Math.max(weights.get(h.name) ?? 0, direct));
    if (!helperCallRes.has(h.name)) {
      helperCallRes.set(h.name, new RegExp(`\\b${h.name}\\s*\\(`, 'g'));
    }
  }
  for (let pass = 0; pass < 4; pass += 1) {
    let changed = false;
    for (const h of helpers) {
      let total = (h.bodyText.match(directRe) ?? []).length;
      for (const [other, w] of weights) {
        if (other === h.name || w === 0) continue;
        const cnt = (h.bodyText.match(helperCallRes.get(other)!) ?? []).length;
        total += cnt * w;
      }
      if (total > (weights.get(h.name) ?? 0)) {
        weights.set(h.name, total);
        changed = true;
      }
    }
    if (!changed) break;
  }
  return { helpers, weights };
}

function findLoopHeaderEnd(
  maskedLines: readonly string[],
  startLine: number,
  headerStartCol: number,
  endLine: number,
): { line: number; col: number } | null {
  let depth = 0;
  for (let m = startLine; m <= endLine; m += 1) {
    const text = maskedLines[m]!;
    const col0 = m === startLine ? headerStartCol : 0;
    for (let k = col0; k < text.length; k += 1) {
      if (text[k] === '(') depth += 1;
      else if (text[k] === ')') {
        depth -= 1;
        if (depth === 0) return { line: m, col: k + 1 };
      }
    }
  }
  return null;
}

function readLoopBody(
  maskedLines: readonly string[],
  bodyStart: { line: number; col: number },
  call: ScannedCall,
  innerHelperLines: ReadonlySet<number>,
): string {
  let braceDepth = 0;
  let parenDepth = 0;
  let sawBrace = false;
  const chunks: string[] = [];
  for (let m = bodyStart.line; m <= call.endLine; m += 1) {
    if (innerHelperLines.has(m)) continue;
    const text = maskedLines[m]!;
    const col0 = m === bodyStart.line ? bodyStart.col : 0;
    const endLim = m === call.endLine ? call.endCol : text.length;
    const slice = text.slice(col0, endLim);
    chunks.push(slice);
    for (const ch of slice) {
      if (ch === '{') {
        braceDepth += 1;
        sawBrace = true;
      } else if (ch === '}') braceDepth -= 1;
      else if (ch === '(') parenDepth += 1;
      else if (ch === ')') parenDepth -= 1;
    }
    if (sawBrace && braceDepth <= 0) break;
    if (
      !sawBrace &&
      parenDepth <= 0 &&
      braceDepth <= 0 &&
      slice.includes(';')
    ) {
      break;
    }
  }
  return chunks.join('\n');
}

/** 扫描测试体内的 for/while 循环是否执行真实子进程 (先越过循环头括号, 避开字面量对象花括号干扰) */
export function hasSubprocessInsideLoop(
  maskedLines: readonly string[],
  call: ScannedCall,
  innerHelperLines: ReadonlySet<number>,
  anySubprocRe: RegExp,
): boolean {
  for (let l = call.startLine; l <= call.endLine; l += 1) {
    if (innerHelperLines.has(l)) continue;
    const loopMatch = maskedLines[l]!.match(/\b(?:for|while)\s*\(/);
    if (loopMatch === null) continue;
    const bodyStart = findLoopHeaderEnd(
      maskedLines,
      l,
      loopMatch.index! + loopMatch[0].length - 1,
      call.endLine,
    );
    if (bodyStart === null) continue;
    const body = readLoopBody(maskedLines, bodyStart, call, innerHelperLines);
    if (anySubprocRe.test(body)) return true;
  }
  return false;
}

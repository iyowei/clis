/**
 * 可变局部变量闭包捕获检测器 (`mut-closure-capture`):
 * - 支持块级箭头、单表达式箭头 (含 semi:false 换行 ASI 收口)、嵌套 function (跳过参数与内联对象返回类型);
 * - 支持逗号多变量 let 与模板插值 `${...}` 深度追踪。
 */
import type { ScannedToken } from './lexer.ts';

const MUT_ASSIGN_OPS: ReadonlySet<string> = new Set(
  '= += -= *= /= %= **= &&= ||= ??= &= |= ^= ++ --'.split(' '),
);

const TYPE_DECL_STOP_KW: ReadonlySet<string> = new Set(
  'export import function class const let var interface type enum return if for while switch try'.split(
    ' ',
  ),
);

const EXPR_CONT_PREV: ReadonlySet<string> = new Set(
  '=> + - * / % ** && || ?? ? : = , . ?. === !== == != < > <= >= & | ^ return await typeof void new !'.split(
    ' ',
  ),
);

const EXPR_CONT_CUR: ReadonlySet<string> = new Set(
  '? : . ?. && || ?? + - * / % ** | & ^ === !== == != < > <= >='.split(' '),
);

const FN_RET_TYPE_PREFIX: ReadonlySet<string> = new Set(
  ': | & => < extends is asserts infer keyof readonly'.split(' '),
);

const MUT_ARRAY_METHODS: ReadonlySet<string> = new Set(
  'push pop shift unshift splice sort'.split(' '),
);

function findNestedFnBodyBrace(
  tokens: readonly ScannedToken[],
  fnIdx: number,
): number {
  let pos = fnIdx + 1;
  if (tokens[pos]?.value === '*') pos += 1;
  if (tokens[pos]?.kind === 'ident') pos += 1;
  if (tokens[pos]?.value === '<') {
    let ang = 0;
    while (pos < tokens.length) {
      const pv = tokens[pos]!.kind === 'punct' ? tokens[pos]!.value : '';
      if (pv === '<') ang += 1;
      else if (pv === '>') {
        ang -= 1;
        if (ang === 0) {
          pos += 1;
          break;
        }
      }
      pos += 1;
    }
  }
  if (tokens[pos]?.value !== '(') return -1;
  let pD = 0;
  while (pos < tokens.length) {
    const pv = tokens[pos]!.kind === 'punct' ? tokens[pos]!.value : '';
    if (pv === '(') pD += 1;
    else if (pv === ')') {
      pD -= 1;
      if (pD === 0) {
        pos += 1;
        break;
      }
    }
    pos += 1;
  }
  let brD = 0;
  let angD = 0;
  let bD = 0;
  while (pos < tokens.length) {
    const pv = tokens[pos]!.kind === 'punct' ? tokens[pos]!.value : '';
    const atTop = pD === 0 && brD === 0 && angD === 0 && bD === 0;
    if (atTop && pv === ';') return -1;
    if (atTop && pv === '{') {
      const prevVal = tokens[pos - 1]?.value ?? '';
      if (!FN_RET_TYPE_PREFIX.has(prevVal)) return pos;
      bD += 1;
      pos += 1;
      continue;
    }
    if (pv === '(') pD += 1;
    else if (pv === ')') pD = Math.max(0, pD - 1);
    else if (pv === '[') brD += 1;
    else if (pv === ']') brD = Math.max(0, brD - 1);
    else if (pv === '<') angD += 1;
    else if (pv === '>') angD = Math.max(0, angD - 1);
    else if (pv === '{' || pv === '${') bD += 1;
    else if (pv === '}') bD = Math.max(0, bD - 1);
    pos += 1;
  }
  return -1;
}

function collectLetDeclNames(
  tokens: readonly ScannedToken[],
  letIdx: number,
  declDepth: number,
): { names: Array<{ name: string; declDepth: number }>; nextIdx: number } {
  const names: Array<{ name: string; declDepth: number }> = [];
  let p = letIdx + 1;
  let subDepth = 0;
  let expectName = true;
  const letLine = tokens[letIdx]!.line;
  while (p < tokens.length) {
    const t = tokens[p]!;
    if (
      t.value === '(' ||
      t.value === '{' ||
      t.value === '${' ||
      t.value === '['
    ) {
      subDepth += 1;
      expectName = false;
    } else if (t.value === ')' || t.value === '}' || t.value === ']') {
      if (subDepth === 0) break;
      subDepth -= 1;
    } else if (subDepth === 0) {
      if (t.value === ';') return { names, nextIdx: p };
      if (t.line > letLine && expectName) break;
      if (t.value === ',') {
        expectName = true;
        p += 1;
        continue;
      }
      if (t.value === '=' || t.value === ':') {
        expectName = false;
      } else if (expectName && t.kind === 'ident') {
        names.push({ name: t.value, declDepth });
        expectName = false;
      } else if (
        t.kind === 'keyword' &&
        (t.value === 'let' ||
          t.value === 'const' ||
          t.value === 'if' ||
          t.value === 'return')
      ) {
        break;
      }
    }
    p += 1;
  }
  return { names, nextIdx: Math.max(letIdx, p - 1) };
}

function skipTopLevelTypeDecl(
  tokens: readonly ScannedToken[],
  startIdx: number,
): number {
  const kw = tokens[startIdx]!.value;
  if (kw === 'interface') {
    let cur = startIdx + 2;
    let angle = 0;
    while (cur < tokens.length) {
      const pv = tokens[cur]!.kind === 'punct' ? tokens[cur]!.value : '';
      if (pv === '<') angle += 1;
      else if (pv === '>' && angle > 0) angle -= 1;
      else if (angle === 0 && pv === '{') break;
      cur += 1;
    }
    if (cur >= tokens.length) return tokens.length - 1;
    let bDepth = 0;
    for (let k = cur; k < tokens.length; k += 1) {
      const pv = tokens[k]!.kind === 'punct' ? tokens[k]!.value : '';
      if (pv === '{' || pv === '${') bDepth += 1;
      else if (pv === '}') {
        bDepth -= 1;
        if (bDepth === 0) return k;
      }
    }
    return tokens.length - 1;
  }

  let depth = 0;
  let angle = 0;
  const startLine = tokens[startIdx]!.line;
  for (let k = startIdx + 1; k < tokens.length; k += 1) {
    const t = tokens[k]!;
    const pv = t.kind === 'punct' ? t.value : '';
    if (pv === '(' || pv === '{' || pv === '${' || pv === '[') depth += 1;
    else if (pv === ')' || pv === '}' || pv === ']')
      depth = Math.max(0, depth - 1);
    else if (pv === '<') angle += 1;
    else if (pv === '>' && angle > 0) angle -= 1;
    else if (depth === 0 && angle === 0) {
      if (pv === ';') return k;
      if (
        t.line > startLine &&
        t.kind === 'keyword' &&
        TYPE_DECL_STOP_KW.has(t.value)
      ) {
        return k - 1;
      }
    }
  }
  return tokens.length - 1;
}

export function detectMutClosureCapture(
  tokens: readonly ScannedToken[],
): boolean {
  const declaredLets: Array<{ name: string; declDepth: number }> = [];
  const blockClosureDepths: number[] = [];
  const pendingFnBodyIndices = new Set<number>();
  let exprClosureParenDepth = -1;
  let exprClosureBraceDepth = -1;
  let exprClosureLine = -1;
  let depth = 0;
  let parenDepth = 0;

  const resetExprClosure = (): void => {
    exprClosureParenDepth = -1;
    exprClosureBraceDepth = -1;
    exprClosureLine = -1;
  };

  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    const prev = tokens[i - 1];
    const next = tokens[i + 1];

    const pv = tok.kind === 'punct' ? tok.value : '';
    const nextPv = next?.kind === 'punct' ? next.value : '';

    if (
      depth === 0 &&
      tok.kind === 'keyword' &&
      (tok.value === 'interface' ||
        (tok.value === 'type' &&
          (tokens[i + 2]?.value === '=' || tokens[i + 2]?.value === '<'))) &&
      tokens[i + 1]?.kind === 'ident'
    ) {
      i = skipTopLevelTypeDecl(tokens, i);
      continue;
    }

    if (
      exprClosureBraceDepth >= 0 &&
      depth === exprClosureBraceDepth &&
      parenDepth === exprClosureParenDepth
    ) {
      if (pv === '{' && prev?.value !== '=>') {
        resetExprClosure();
      } else if (tok.line > exprClosureLine) {
        const continues =
          (prev !== undefined && EXPR_CONT_PREV.has(prev.value)) ||
          EXPR_CONT_CUR.has(tok.value);
        if (continues) exprClosureLine = tok.line;
        else resetExprClosure();
      }
    }

    if (pv === '(') parenDepth += 1;
    else if (pv === ')') {
      if (exprClosureParenDepth > 0 && parenDepth === exprClosureParenDepth) {
        resetExprClosure();
      }
      parenDepth = Math.max(0, parenDepth - 1);
    }

    if (pv === '=>' && next !== undefined) {
      if (nextPv === '{') {
        blockClosureDepths.push(depth + 1);
        resetExprClosure();
      } else {
        exprClosureParenDepth = parenDepth;
        exprClosureBraceDepth = depth;
        exprClosureLine = tok.line;
      }
      continue;
    }

    if (tok.kind === 'keyword' && tok.value === 'function' && i > 0) {
      const bodyIdx = findNestedFnBodyBrace(tokens, i);
      if (bodyIdx >= 0) pendingFnBodyIndices.add(bodyIdx);
      continue;
    }

    if (pv === '{' || pv === '${') {
      depth += 1;
      if (pendingFnBodyIndices.has(i)) blockClosureDepths.push(depth);
      continue;
    }

    if (pv === '}') {
      if (
        blockClosureDepths.length > 0 &&
        blockClosureDepths[blockClosureDepths.length - 1] === depth
      ) {
        blockClosureDepths.pop();
      }
      for (let k = declaredLets.length - 1; k >= 0; k -= 1) {
        if (declaredLets[k]!.declDepth >= depth) declaredLets.splice(k, 1);
      }
      depth = Math.max(0, depth - 1);
      if (exprClosureBraceDepth >= 0 && depth < exprClosureBraceDepth) {
        resetExprClosure();
      }
      continue;
    }

    if (
      exprClosureBraceDepth >= 0 &&
      depth === exprClosureBraceDepth &&
      parenDepth === exprClosureParenDepth &&
      (pv === ';' || pv === ',')
    ) {
      resetExprClosure();
      continue;
    }

    if (tok.kind === 'keyword' && tok.value === 'let') {
      const { names } = collectLetDeclNames(tokens, i, depth);
      for (const item of names) declaredLets.push(item);
      continue;
    }

    const blockTop =
      blockClosureDepths.length > 0
        ? blockClosureDepths[blockClosureDepths.length - 1]!
        : -1;
    const exprDepth =
      exprClosureBraceDepth >= 0 ? exprClosureBraceDepth + 1 : -1;
    const activeClosureDepth = Math.max(blockTop, exprDepth);

    if (
      activeClosureDepth > 0 &&
      tok.kind === 'ident' &&
      prev?.value !== '.' &&
      prev?.value !== '?.'
    ) {
      let innermostDeclDepth = -1;
      for (let k = declaredLets.length - 1; k >= 0; k -= 1) {
        if (declaredLets[k]!.name === tok.value) {
          innermostDeclDepth = declaredLets[k]!.declDepth;
          break;
        }
      }
      if (innermostDeclDepth < 0 || innermostDeclDepth >= activeClosureDepth) {
        continue;
      }
      if (
        (next?.kind === 'punct' && MUT_ASSIGN_OPS.has(next.value)) ||
        (prev?.kind === 'punct' &&
          (prev.value === '++' || prev.value === '--')) ||
        (next?.value === '.' &&
          MUT_ARRAY_METHODS.has(tokens[i + 2]?.value ?? ''))
      ) {
        return true;
      }
    }
  }
  return false;
}

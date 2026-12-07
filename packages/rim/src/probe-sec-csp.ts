/**
 * `sec` 探针 CSP3 零正则解析与策略审计子模块 (`probe-sec-csp.ts`)。
 * - 支持单策略与 RFC/CSP3 逗号分隔多策略交集语义 (兼容 CDN + 源站下发多条 CSP 头);
 * - 同名指令首条生效, 独立校验 `script-src` / `script-src-elem` / `script-src-attr` 防止互相掩盖 `'unsafe-inline'`;
 * - 独立校验 `style-src` / `style-src-elem` / `style-src-attr`: 当脚本已严格收敛且 `style-src-elem` 无裸 `'unsafe-inline'`、仅因内联 `style="..."` 保留 `style-src-attr 'unsafe-inline'` 时不再误报宽泛 `sec:csp-style-unsafe-inline`;
 * - 无 `script-src` 且无 `default-src` 时发出告警而非假绿。
 */
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import type { ProbeFinding } from './types.ts';

export interface ParsedCsp {
  readonly raw: string;
  readonly directives: Readonly<Record<string, readonly string[]>>;
}

const NONCE_OR_HASH_RE =
  /^'(?:nonce-[A-Za-z0-9+/=_-]+|sha(?:256|384|512)-[A-Za-z0-9+/=_-]+)'$/i;

function splitDirectiveValues(
  rawHeader: string,
  start: number,
  end: number,
): string[] {
  const vals: string[] = [];
  let p = start;
  while (p < end) {
    while (p < end && rawHeader.charCodeAt(p) <= 32) p += 1;
    if (p >= end) break;
    let tokEnd = p;
    while (tokEnd < end && rawHeader.charCodeAt(tokEnd) > 32) tokEnd += 1;
    vals.push(rawHeader.slice(p, tokEnd));
    p = tokEnd;
  }
  return vals;
}

function parseSinglePolicySlice(
  rawHeader: string,
  sliceStart: number,
  sliceEnd: number,
): ParsedCsp {
  const directives: Record<string, string[]> = {};
  let i = sliceStart;
  while (i < sliceEnd) {
    let end = rawHeader.indexOf(';', i);
    if (end === -1 || end > sliceEnd) end = sliceEnd;
    while (i < end && rawHeader.charCodeAt(i) <= 32) i += 1;
    if (i < end) {
      let nameEnd = i;
      while (nameEnd < end && rawHeader.charCodeAt(nameEnd) > 32) nameEnd += 1;
      const name = rawHeader.slice(i, nameEnd).toLowerCase();
      if (!Object.hasOwn(directives, name)) {
        directives[name] = splitDirectiveValues(rawHeader, nameEnd, end);
      }
    }
    i = end + 1;
  }
  return { raw: rawHeader.slice(sliceStart, sliceEnd).trim(), directives };
}

/** 严格按 CSP3 规范解析多条逗号分隔策略 (单策略零额外切分快路径) */
export function parseCspList(rawHeader: string): ParsedCsp[] {
  const len = rawHeader.length;
  if (rawHeader.indexOf(',') === -1) {
    return [parseSinglePolicySlice(rawHeader, 0, len)];
  }
  const policies: ParsedCsp[] = [];
  let start = 0;
  while (start < len) {
    let comma = rawHeader.indexOf(',', start);
    if (comma === -1) comma = len;
    const pol = parseSinglePolicySlice(rawHeader, start, comma);
    if (Object.keys(pol.directives).length > 0) policies.push(pol);
    start = comma + 1;
  }
  return policies.length > 0
    ? policies
    : [parseSinglePolicySlice(rawHeader, 0, len)];
}

/** 严格按 CSP3 规范解析策略串 (同名指令首条生效, 零正则扫描快路径) */
export function parseCsp(rawHeader: string): ParsedCsp {
  if (rawHeader.indexOf(',') === -1) {
    return parseSinglePolicySlice(rawHeader, 0, rawHeader.length);
  }
  const list = parseCspList(rawHeader);
  const merged: Record<string, readonly string[]> = {};
  for (const pol of list) {
    for (const [k, v] of Object.entries(pol.directives)) {
      if (!Object.hasOwn(merged, k)) merged[k] = v;
    }
  }
  return { raw: rawHeader, directives: merged };
}

function effectiveDirective(
  csp: ParsedCsp,
  name: string,
  fallbackToDefault = true,
): readonly string[] | undefined {
  if (Object.hasOwn(csp.directives, name)) return csp.directives[name];
  if (fallbackToDefault && Object.hasOwn(csp.directives, 'default-src')) {
    return csp.directives['default-src'];
  }
  return undefined;
}

function inspectScriptTokens(tokens: readonly string[]): {
  bareUnsafeInline: boolean;
  unsafeEval: boolean;
} {
  let hasUnsafeInline = false;
  let hasUnsafeEval = false;
  let hasHashOrNonce = false;
  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    const lower = tok.toLowerCase();
    if (lower === "'unsafe-inline'") hasUnsafeInline = true;
    else if (lower === "'unsafe-eval'") hasUnsafeEval = true;
    else if (NONCE_OR_HASH_RE.test(tok)) hasHashOrNonce = true;
  }
  return {
    bareUnsafeInline: hasUnsafeInline && !hasHashOrNonce,
    unsafeEval: hasUnsafeEval,
  };
}

const STYLE_WIDE_SOURCES: ReadonlySet<string> = new Set([
  '*',
  'http:',
  'https:',
  'data:',
]);

function inspectStyleTokens(tokens: readonly string[]): {
  hasUnsafeInline: boolean;
  bareUnsafeInline: boolean;
  hasHashOrNonce: boolean;
  hasWideSource: boolean;
} {
  let hasUnsafeInline = false;
  let hasHashOrNonce = false;
  let hasWideSource = false;
  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    const lower = tok.toLowerCase();
    if (lower === "'unsafe-inline'") hasUnsafeInline = true;
    else if (NONCE_OR_HASH_RE.test(tok)) hasHashOrNonce = true;
    else if (STYLE_WIDE_SOURCES.has(lower)) hasWideSource = true;
  }
  return {
    hasUnsafeInline,
    bareUnsafeInline: hasUnsafeInline && !hasHashOrNonce,
    hasHashOrNonce,
    hasWideSource,
  };
}

interface PolicyIntersectionState {
  anyPolicyConstrainsScript: boolean;
  anyPolicyBlocksBareInline: boolean;
  anyPolicyBlocksEval: boolean;
  anyPolicyAllowsEval: boolean;
  anyPolicyAllowsScriptAttrInline: boolean;
  anyPolicyBlocksScriptAttrInline: boolean;
  scriptAttrInlineSample: string;
  unsafeInlineSample: string;
  unsafeEvalSample: string;
  anyPolicyConstrainsStyleElem: boolean;
  anyPolicyBlocksStyleElemInline: boolean;
  anyPolicyConvergesStyleElem: boolean;
  styleElemInlineSample: string;
  anyPolicyConstrainsStyleAttr: boolean;
  anyPolicyBlocksStyleAttrInline: boolean;
  styleAttrInlineSample: string;
  hasFrameAncestors: boolean;
  hasBaseUri: boolean;
  hasObjectSrcNone: boolean;
  objectSrcSample: string;
}

function intersectCspPolicies(
  policies: readonly ParsedCsp[],
): PolicyIntersectionState {
  const st: PolicyIntersectionState = {
    anyPolicyConstrainsScript: false,
    anyPolicyBlocksBareInline: false,
    anyPolicyBlocksEval: false,
    anyPolicyAllowsEval: false,
    anyPolicyAllowsScriptAttrInline: false,
    anyPolicyBlocksScriptAttrInline: false,
    scriptAttrInlineSample: '',
    unsafeInlineSample: '',
    unsafeEvalSample: '',
    anyPolicyConstrainsStyleElem: false,
    anyPolicyBlocksStyleElemInline: false,
    anyPolicyConvergesStyleElem: false,
    styleElemInlineSample: '',
    anyPolicyConstrainsStyleAttr: false,
    anyPolicyBlocksStyleAttrInline: false,
    styleAttrInlineSample: '',
    hasFrameAncestors: false,
    hasBaseUri: false,
    hasObjectSrcNone: false,
    objectSrcSample: '',
  };

  for (let i = 0; i < policies.length; i += 1) {
    const pol = policies[i]!;
    const scriptSrc = effectiveDirective(pol, 'script-src', true);
    const scriptSrcElem = effectiveDirective(pol, 'script-src-elem', false);
    const scriptSrcAttr = effectiveDirective(pol, 'script-src-attr', false);
    if (scriptSrc !== undefined || scriptSrcElem !== undefined) {
      st.anyPolicyConstrainsScript = true;
      const srcCheck =
        scriptSrc !== undefined
          ? inspectScriptTokens(scriptSrc)
          : { bareUnsafeInline: false, unsafeEval: false };
      const elemCheck =
        scriptSrcElem !== undefined
          ? inspectScriptTokens(scriptSrcElem)
          : { bareUnsafeInline: false, unsafeEval: false };
      const policyInlineUnsafe =
        srcCheck.bareUnsafeInline || elemCheck.bareUnsafeInline;
      const policyEvalUnsafe = srcCheck.unsafeEval || elemCheck.unsafeEval;
      if (!policyInlineUnsafe && scriptSrc !== undefined) {
        st.anyPolicyBlocksBareInline = true;
      } else if (policyInlineUnsafe && st.unsafeInlineSample === '') {
        st.unsafeInlineSample = sanitizeLine(
          [...(scriptSrc ?? []), ...(scriptSrcElem ?? [])].join(' '),
        );
      }
      if (!policyEvalUnsafe && scriptSrc !== undefined) {
        st.anyPolicyBlocksEval = true;
      } else if (policyEvalUnsafe) {
        st.anyPolicyAllowsEval = true;
        if (st.unsafeEvalSample === '') {
          st.unsafeEvalSample = sanitizeLine(
            [...(scriptSrc ?? []), ...(scriptSrcElem ?? [])].join(' '),
          );
        }
      }
    }
    const effScriptAttr = scriptSrcAttr ?? scriptSrc;
    if (effScriptAttr !== undefined) {
      if (inspectScriptTokens(effScriptAttr).bareUnsafeInline) {
        st.anyPolicyAllowsScriptAttrInline = true;
        if (st.scriptAttrInlineSample === '') {
          st.scriptAttrInlineSample = sanitizeLine(effScriptAttr.join(' '));
        }
      } else {
        st.anyPolicyBlocksScriptAttrInline = true;
      }
    }

    const styleSrc = effectiveDirective(pol, 'style-src', true);
    const styleSrcElem = effectiveDirective(pol, 'style-src-elem', false);
    const styleSrcAttr = effectiveDirective(pol, 'style-src-attr', false);
    const effStyleElem = styleSrcElem ?? styleSrc;
    if (effStyleElem !== undefined) {
      st.anyPolicyConstrainsStyleElem = true;
      const elemStyle = inspectStyleTokens(effStyleElem);
      if (!elemStyle.bareUnsafeInline) {
        st.anyPolicyBlocksStyleElemInline = true;
        if (!elemStyle.hasWideSource) {
          st.anyPolicyConvergesStyleElem = true;
        }
      } else if (st.styleElemInlineSample === '') {
        st.styleElemInlineSample = sanitizeLine(effStyleElem.join(' '));
      }
    }
    const effStyleAttr = styleSrcAttr ?? styleSrc;
    if (effStyleAttr !== undefined) {
      st.anyPolicyConstrainsStyleAttr = true;
      if (!inspectStyleTokens(effStyleAttr).bareUnsafeInline) {
        st.anyPolicyBlocksStyleAttrInline = true;
      } else if (st.styleAttrInlineSample === '') {
        st.styleAttrInlineSample = sanitizeLine(effStyleAttr.join(' '));
      }
    }

    if (effectiveDirective(pol, 'frame-ancestors', false) !== undefined) {
      st.hasFrameAncestors = true;
    }
    if (effectiveDirective(pol, 'base-uri', false) !== undefined) {
      st.hasBaseUri = true;
    }
    const objSrc = effectiveDirective(pol, 'object-src', true);
    if (objSrc !== undefined) {
      if (objSrc.some((tok) => tok.toLowerCase() === "'none'")) {
        st.hasObjectSrcNone = true;
      } else if (st.objectSrcSample === '') {
        st.objectSrcSample = sanitizeLine(objSrc.join(' '));
      }
    }
  }
  return st;
}

/** 审计单份或多份逗号分隔响应头中的 CSP3 规则 (严格遵循多策略交集语义) */
export function auditCspHeader(
  rawCsp: string | undefined,
  locale: RimLocale,
  required: boolean,
): { parsed: ParsedCsp | null; findings: ProbeFinding[] } {
  const findings: ProbeFinding[] = [];
  if (rawCsp === undefined || rawCsp.trim() === '') {
    findings.push({
      id: 'sec:csp-missing',
      probe: 'sec',
      status: required ? 'FAIL' : 'WARN',
      title: rimT(
        locale,
        '缺少 Content-Security-Policy (CSP) 响应头',
        'Missing Content-Security-Policy (CSP) header',
      ),
    });
    return { parsed: null, findings };
  }

  const policies = parseCspList(rawCsp);
  const parsed = policies.length === 1 ? policies[0]! : parseCsp(rawCsp);
  const st = intersectCspPolicies(policies);
  const scriptAttrUnsafe =
    st.anyPolicyAllowsScriptAttrInline && !st.anyPolicyBlocksScriptAttrInline;

  if (!st.anyPolicyConstrainsScript) {
    findings.push({
      id: 'sec:csp-script-src-missing',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        'CSP 缺少 script-src 与 default-src 指令, 无法约束内联脚本与 eval',
        'CSP is missing both script-src and default-src; inline scripts and eval are unrestricted',
      ),
    });
  } else if (!st.anyPolicyBlocksBareInline || scriptAttrUnsafe) {
    findings.push({
      id: 'sec:csp-script-unsafe-inline',
      probe: 'sec',
      status: 'FAIL',
      title: rimT(
        locale,
        "CSP script-src 包含危险的 'unsafe-inline' 且无 hash/nonce 约束",
        "CSP script-src allows 'unsafe-inline' without hash/nonce",
      ),
      value:
        st.unsafeInlineSample || st.scriptAttrInlineSample || 'unrestricted',
    });
  } else {
    findings.push({
      id: 'sec:csp-script-inline-safe',
      probe: 'sec',
      status: 'PASS',
      title: rimT(
        locale,
        "CSP script-src 未开放裸 'unsafe-inline'",
        "CSP script-src blocks bare 'unsafe-inline'",
      ),
    });
  }

  const scriptEvalUnsafe = st.anyPolicyAllowsEval && !st.anyPolicyBlocksEval;
  if (scriptEvalUnsafe) {
    findings.push({
      id: 'sec:csp-script-unsafe-eval',
      probe: 'sec',
      status: 'FAIL',
      title: rimT(
        locale,
        "CSP script-src 包含危险的 JS 'unsafe-eval'",
        "CSP script-src allows dangerous JS 'unsafe-eval'",
      ),
      value: st.unsafeEvalSample,
    });
  }

  const scriptStrict =
    st.anyPolicyConstrainsScript &&
    st.anyPolicyBlocksBareInline &&
    !scriptEvalUnsafe &&
    !scriptAttrUnsafe;
  const styleElemUnsafe =
    st.anyPolicyConstrainsStyleElem && !st.anyPolicyBlocksStyleElemInline;
  const styleAttrUnsafe =
    st.anyPolicyConstrainsStyleAttr && !st.anyPolicyBlocksStyleAttrInline;

  if (styleElemUnsafe) {
    findings.push({
      id: 'sec:csp-style-unsafe-inline',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        "CSP style-src / style-src-elem 使用了 'unsafe-inline' (建议按需收紧为 hash/nonce)",
        "CSP style-src / style-src-elem uses 'unsafe-inline' (consider tightening to hash/nonce)",
      ),
      value: st.styleElemInlineSample,
    });
  } else if (
    styleAttrUnsafe &&
    (!scriptStrict || !st.anyPolicyConvergesStyleElem)
  ) {
    findings.push({
      id: 'sec:csp-style-unsafe-inline',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        !scriptStrict
          ? "CSP script-src 未完全收敛时 style-src-attr 仍包含 'unsafe-inline'"
          : "CSP style-src-elem 未收敛时 style-src-attr 仍包含 'unsafe-inline'",
        !scriptStrict
          ? "CSP style-src-attr uses 'unsafe-inline' while script-src is not strictly locked down"
          : "CSP style-src-attr uses 'unsafe-inline' while style-src-elem is not tightly restricted",
      ),
      value: st.styleAttrInlineSample,
    });
  }

  if (!st.hasFrameAncestors) {
    findings.push({
      id: 'sec:csp-frame-ancestors',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        'CSP 缺少 frame-ancestors 点击劫持防护指令',
        'CSP is missing frame-ancestors clickjacking directive',
      ),
    });
  }

  if (!st.hasBaseUri) {
    findings.push({
      id: 'sec:csp-base-uri',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        "CSP 缺少 base-uri 指令 (推荐 base-uri 'none' 或 'self')",
        "CSP is missing base-uri directive (recommend base-uri 'none' or 'self')",
      ),
    });
  }

  if (!st.hasObjectSrcNone) {
    findings.push({
      id: 'sec:csp-object-src',
      probe: 'sec',
      status: 'WARN',
      title: rimT(
        locale,
        "CSP object-src 未锁定为 'none'",
        "CSP object-src is not locked to 'none'",
      ),
      value: st.objectSrcSample || 'missing',
    });
  }

  return { parsed, findings };
}

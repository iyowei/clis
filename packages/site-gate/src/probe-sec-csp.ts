/**
 * `sec` 探针 CSP3 零正则解析与策略审计子模块 (`probe-sec-csp.ts`)。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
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

/** 严格按 CSP3 规范解析策略串 (同名指令首条生效, 零正则扫描快路径) */
export function parseCsp(rawHeader: string): ParsedCsp {
  const directives: Record<string, string[]> = {};
  const len = rawHeader.length;
  let i = 0;
  while (i < len) {
    let end = rawHeader.indexOf(';', i);
    if (end === -1) end = len;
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
  return { raw: rawHeader, directives };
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

/** 审计单份响应头中的 CSP3 规则 */
export function auditCspHeader(
  rawCsp: string | undefined,
  locale: SiteGateLocale,
  required: boolean,
): { parsed: ParsedCsp | null; findings: ProbeFinding[] } {
  const findings: ProbeFinding[] = [];
  if (rawCsp === undefined || rawCsp.trim() === '') {
    findings.push({
      id: 'sec:csp-missing',
      probe: 'sec',
      status: required ? 'FAIL' : 'WARN',
      title: sgT(
        locale,
        '缺少 Content-Security-Policy (CSP) 响应头',
        'Missing Content-Security-Policy (CSP) header',
      ),
    });
    return { parsed: null, findings };
  }

  const parsed = parseCsp(rawCsp);
  const scriptSrc = effectiveDirective(parsed, 'script-src', true) ?? [];
  const scriptSrcElem =
    effectiveDirective(parsed, 'script-src-elem', false) ?? [];
  const combinedScript =
    scriptSrcElem.length > 0 ? [...scriptSrc, ...scriptSrcElem] : scriptSrc;
  const styleSrc = effectiveDirective(parsed, 'style-src', true) ?? [];
  const objectSrc = effectiveDirective(parsed, 'object-src', true);
  const frameAncestors = effectiveDirective(parsed, 'frame-ancestors', false);
  const baseUri = effectiveDirective(parsed, 'base-uri', false);

  let scriptUnsafeInline = false;
  let scriptUnsafeEval = false;
  let hasScriptHashOrNonce = false;
  for (let i = 0; i < combinedScript.length; i += 1) {
    const tok = combinedScript[i]!;
    const lower = tok.toLowerCase();
    if (lower === "'unsafe-inline'") scriptUnsafeInline = true;
    else if (lower === "'unsafe-eval'") scriptUnsafeEval = true;
    else if (NONCE_OR_HASH_RE.test(tok)) hasScriptHashOrNonce = true;
  }

  let styleUnsafeInline = false;
  for (let i = 0; i < styleSrc.length; i += 1) {
    if (styleSrc[i]!.toLowerCase() === "'unsafe-inline'") {
      styleUnsafeInline = true;
      break;
    }
  }

  if (scriptUnsafeInline && !hasScriptHashOrNonce) {
    findings.push({
      id: 'sec:csp-script-unsafe-inline',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        "CSP script-src 包含危险的 'unsafe-inline' 且无 hash/nonce 约束",
        "CSP script-src allows 'unsafe-inline' without hash/nonce",
      ),
      value: combinedScript.join(' '),
    });
  } else {
    findings.push({
      id: 'sec:csp-script-inline-safe',
      probe: 'sec',
      status: 'PASS',
      title: sgT(
        locale,
        "CSP script-src 未开放裸 'unsafe-inline'",
        "CSP script-src blocks bare 'unsafe-inline'",
      ),
    });
  }

  if (scriptUnsafeEval) {
    findings.push({
      id: 'sec:csp-script-unsafe-eval',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        "CSP script-src 包含危险的 JS 'unsafe-eval'",
        "CSP script-src allows dangerous JS 'unsafe-eval'",
      ),
      value: combinedScript.join(' '),
    });
  }

  if (styleUnsafeInline) {
    findings.push({
      id: 'sec:csp-style-unsafe-inline',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        "CSP style-src 使用了 'unsafe-inline' (建议按需收紧为 hash)",
        "CSP style-src uses 'unsafe-inline' (consider tightening to hashes)",
      ),
      value: styleSrc.join(' '),
    });
  }

  if (frameAncestors === undefined) {
    findings.push({
      id: 'sec:csp-frame-ancestors',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        'CSP 缺少 frame-ancestors 点击劫持防护指令',
        'CSP is missing frame-ancestors clickjacking directive',
      ),
    });
  }

  if (baseUri === undefined) {
    findings.push({
      id: 'sec:csp-base-uri',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        "CSP 缺少 base-uri 指令 (推荐 base-uri 'none' 或 'self')",
        "CSP is missing base-uri directive (recommend base-uri 'none' or 'self')",
      ),
    });
  }

  if (
    objectSrc === undefined ||
    !objectSrc.some((t) => t.toLowerCase() === "'none'")
  ) {
    findings.push({
      id: 'sec:csp-object-src',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        "CSP object-src 未锁定为 'none'",
        "CSP object-src is not locked to 'none'",
      ),
      value: objectSrc?.join(' ') ?? 'missing',
    });
  }

  return { parsed, findings };
}

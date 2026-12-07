/**
 * Lighthouse LHR AI 友好根因诊断摘要纯函数提取器 (`lighthouse-diagnostics.ts`):
 * - `lcpElement`: DOM selector、nodeLabel、TTFB / loadDelay / loadDuration / renderDelay 拆解;
 * - `opportunities`: Top 5 (`unminified-javascript` / `unused-javascript` / `cache-insight` / `render-blocking-insight`);
 * - `deprecations`: 弃用 API 名称、原因、文档链接与 `sourceCodeLocation` (URL + 行列号);
 * - `consoleErrors`: 控制台错误原因、来源分类、错误/API 标识与 `sourceCodeLocation` (URL + 行列号)。
 */
import { sanitizeLine } from './locale.ts';

export interface LighthouseSourceLocation {
  readonly url: string;
  readonly line: number | null;
  readonly column: number | null;
  readonly originalFile?: string;
  readonly originalLine?: number | null;
  readonly originalColumn?: number | null;
}

export interface LighthouseLcpElementSummary {
  readonly selector: string | null;
  readonly nodeLabel: string | null;
  readonly snippet?: string;
  readonly ttfbMs: number | null;
  readonly loadDelayMs?: number | null;
  readonly loadDurationMs?: number | null;
  readonly renderDelayMs: number | null;
}

export type LighthouseOpportunityAuditId =
  | 'unminified-javascript'
  | 'unused-javascript'
  | 'cache-insight'
  | 'render-blocking-insight';

export interface LighthouseOpportunityItem {
  readonly auditId: LighthouseOpportunityAuditId;
  readonly url: string;
  readonly wastedBytes: number | null;
  readonly totalBytes: number | null;
  readonly wastedMs?: number | null;
  readonly wastedPercent?: number | null;
  readonly cacheLifetimeMs?: number | null;
}

export interface LighthouseDeprecationItem {
  readonly reason: string;
  readonly api: string | null;
  readonly sourceCodeLocation: LighthouseSourceLocation | null;
  readonly docsUrl?: string;
}

export interface LighthouseConsoleErrorItem {
  readonly reason: string;
  readonly source: string | null;
  readonly api: string | null;
  readonly sourceCodeLocation: LighthouseSourceLocation | null;
}

export interface RawDiagnosticAuditItem {
  readonly id?: string;
  readonly score?: number | null;
  readonly scoreDisplayMode?: string;
  readonly details?: {
    readonly type?: string;
    readonly items?: readonly Record<string, unknown>[];
  };
}

const MAX_OPPORTUNITIES = 5;
const MAX_DIAGNOSTIC_ENTRIES = 20;
const STRIP_URLS_RE =
  /(?:https?|wss?|chrome|devtools):\/\/[^\s"'<>)\u3000-\u303f\uff00-\uffef]+/gi;
const BACKTICK_API_GLOBAL_RE = /`([^`]{2,120})`/g;
const DEPRECATED_SUBJECT_RE =
  /^(?:The\s+)?((?:(?!(?:is|are|has|have|will|may|deprecated|removed)\b)[A-Za-z_][A-Za-z0-9_.()-]*)(?:\s+(?!(?:is|are|has|have|will|may|deprecated|removed|on|in|for|from|by|with|to|of)\b)[A-Za-z_][A-Za-z0-9_.()-]*){0,3})\s+(?:(?:on|in|for|from)\s+[^.,;]{1,40}?\s+)?(?:is|are|has been|have been|will be|may no longer be)\s+(?:deprecated|removed|not standardized|vendor-specific|used|requested|supported)/i;
const DOTTED_API_GLOBAL_RE =
  /\b([A-Za-z_$][A-Za-z0-9_$]*(?:\.[A-Za-z_$][A-Za-z0-9_$]*)+(?:(?:\(\))|\b))/g;
const KNOWN_WEB_API_RE =
  /\b(XMLHttpRequest|XSLTProcessor|MutationEvent|SVGUseElement|SharedArrayBuffer|WebSQL|AppCache|webkitRequestAnimationFrame|webkitCancelAnimationFrame|webkitStorageInfo|Notification API|Fenced Frame API|Attribution Reporting|LanguageModel)\b/;
const NON_API_SUFFIX_RE =
  /\.(?:[cm]?[tj]sx?|css|scss|less|html?|json|map|svg|png|jpe?g|webp|avif|gif|ico|woff2?|ttf|eot|wasm|xml|txt|md|pdf|mp4|webm|com|org|net|io|dev|gle|app|gov|edu|co|uk|cn|de|fr|jp|world|site|xyz|info|biz|me|ai)$/i;
const VERSION_TOKEN_RE = /^v?\d+(?:\.\d+)+$/i;
const JS_ERROR_CLASS_RE =
  /\b(?:Uncaught\s+)?((?:Type|Reference|Syntax|Range|URI|Eval|Aggregate|DOM|Security|Network|Abort)?Error|DOMException)\b/;
const CSP_DIRECTIVE_RE = /Content Security Policy directive:\s*"([^"]{1,80})"/i;
const PERMISSIONS_POLICY_RE =
  /Permissions policy violation:\s*([A-Za-z0-9_-]{1,64})/i;

function isObj(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === 'object' && !Array.isArray(v);
}

function cleanStr(v: unknown, maxLen = 0): string | null {
  if (typeof v !== 'string') return null;
  const cleaned = sanitizeLine(v).trim();
  if (cleaned === '') return null;
  if (maxLen > 0 && cleaned.length > maxLen) {
    return `${cleaned.slice(0, maxLen - 1)}…`;
  }
  return cleaned;
}

function roundNonNeg(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isFinite(v)) return null;
  const n = Math.round(v);
  return n >= 0 ? n : null;
}

function roundPercent(v: unknown): number | null {
  return typeof v === 'number' && Number.isFinite(v) && v >= 0
    ? Math.round(v * 10) / 10
    : null;
}

function extractSourceLocation(
  primary: unknown,
  fallbackItem?: Record<string, unknown>,
): LighthouseSourceLocation | null {
  const src = isObj(primary) ? primary : fallbackItem;
  if (!isObj(src)) return null;
  const url = cleanStr(src.url, 512);
  if (url === null) return null;
  const line = roundNonNeg(src.line ?? src.lineNumber);
  const column = roundNonNeg(src.column ?? src.columnNumber);
  const orig = isObj(src.original) ? src.original : null;
  const originalFile = orig !== null ? cleanStr(orig.file, 512) : null;
  const originalLine = orig !== null ? roundNonNeg(orig.line) : null;
  const originalColumn = orig !== null ? roundNonNeg(orig.column) : null;
  return {
    url,
    line,
    column,
    ...(originalFile !== null ? { originalFile } : {}),
    ...(originalLine !== null ? { originalLine } : {}),
    ...(originalColumn !== null ? { originalColumn } : {}),
  };
}

interface LcpNodeAcc {
  selector: string | null;
  nodeLabel: string | null;
  snippet: string | null;
}

interface LcpPhaseAcc {
  ttfbMs: number | null;
  loadDelayMs: number | null;
  loadDurationMs: number | null;
  renderDelayMs: number | null;
}

function readNodeFields(node: Record<string, unknown>, acc: LcpNodeAcc): void {
  if (acc.selector === null) acc.selector = cleanStr(node.selector, 300);
  if (acc.nodeLabel === null) acc.nodeLabel = cleanStr(node.nodeLabel, 200);
  if (acc.snippet === null) acc.snippet = cleanStr(node.snippet, 200);
}

const LCP_PHASE_MAP: Readonly<Record<string, keyof LcpPhaseAcc>> = {
  timetofirstbyte: 'ttfbMs',
  ttfb: 'ttfbMs',
  resourceloaddelay: 'loadDelayMs',
  'load delay': 'loadDelayMs',
  'resource load delay': 'loadDelayMs',
  资源加载延迟: 'loadDelayMs',
  加载延迟: 'loadDelayMs',
  resourceloadduration: 'loadDurationMs',
  'load time': 'loadDurationMs',
  'load duration': 'loadDurationMs',
  'resource load duration': 'loadDurationMs',
  资源加载时长: 'loadDurationMs',
  加载时间: 'loadDurationMs',
  elementrenderdelay: 'renderDelayMs',
  'render delay': 'renderDelayMs',
  'element render delay': 'renderDelayMs',
  元素渲染延迟: 'renderDelayMs',
};

function applyLcpSubpartRow(
  row: Record<string, unknown>,
  acc: LcpPhaseAcc,
): void {
  const k = cleanStr(row.subpart ?? row.phase ?? row.label)?.toLowerCase();
  const dur = roundNonNeg(row.duration ?? row.timing);
  if (k === undefined || dur === null) return;
  const field = k.startsWith('第一字节时间') ? 'ttfbMs' : LCP_PHASE_MAP[k];
  if (field !== undefined) acc[field] = dur;
}

function consumeLcpTableRows(
  rows: readonly unknown[],
  nodeAcc: LcpNodeAcc,
  phaseAcc: LcpPhaseAcc,
): void {
  for (const row of rows) {
    if (!isObj(row)) continue;
    if (isObj(row.node)) readNodeFields(row.node, nodeAcc);
    applyLcpSubpartRow(row, phaseAcc);
  }
}

/** 提取 LCP 关键元素与子阶段拆解 (兼容 Lighthouse 13 `lcp-breakdown-insight` 与旧版 `largest-contentful-paint-element`) */
export function extractLcpElement(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseLcpElementSummary | undefined {
  const candidates = [
    audits['lcp-breakdown-insight'],
    audits['largest-contentful-paint-element'],
  ];
  const nodeAcc: LcpNodeAcc = {
    selector: null,
    nodeLabel: null,
    snippet: null,
  };
  const phaseAcc: LcpPhaseAcc = {
    ttfbMs: null,
    loadDelayMs: null,
    loadDurationMs: null,
    renderDelayMs: null,
  };
  for (const audit of candidates) {
    const items = audit?.details?.items;
    if (!Array.isArray(items)) continue;
    for (const item of items) {
      if (!isObj(item)) continue;
      if (item.type === 'node') {
        readNodeFields(item, nodeAcc);
        continue;
      }
      if (isObj(item.node)) readNodeFields(item.node, nodeAcc);
      if (item.type === 'table' && Array.isArray(item.items)) {
        consumeLcpTableRows(item.items, nodeAcc, phaseAcc);
      } else {
        applyLcpSubpartRow(item, phaseAcc);
      }
    }
  }
  if (
    nodeAcc.selector === null &&
    nodeAcc.nodeLabel === null &&
    phaseAcc.ttfbMs === null &&
    phaseAcc.renderDelayMs === null
  ) {
    return undefined;
  }
  return {
    selector: nodeAcc.selector,
    nodeLabel: nodeAcc.nodeLabel,
    ...(nodeAcc.snippet !== null ? { snippet: nodeAcc.snippet } : {}),
    ttfbMs: phaseAcc.ttfbMs,
    ...(phaseAcc.loadDelayMs !== null
      ? { loadDelayMs: phaseAcc.loadDelayMs }
      : {}),
    ...(phaseAcc.loadDurationMs !== null
      ? { loadDurationMs: phaseAcc.loadDurationMs }
      : {}),
    renderDelayMs: phaseAcc.renderDelayMs,
  };
}

function opportunityImpactScore(item: LighthouseOpportunityItem): number {
  if (item.wastedBytes !== null) return item.wastedBytes;
  if (
    item.wastedMs !== undefined &&
    item.wastedMs !== null &&
    item.wastedMs > 0
  ) {
    return Math.max(item.totalBytes ?? 0, item.wastedMs * 200);
  }
  return item.totalBytes ?? 0;
}

const OPPORTUNITY_AUDIT_SPECS: ReadonlyArray<
  readonly [LighthouseOpportunityAuditId, readonly string[]]
> = [
  ['unminified-javascript', ['unminified-javascript']],
  ['unused-javascript', ['unused-javascript']],
  ['cache-insight', ['cache-insight', 'uses-long-cache-ttl']],
  [
    'render-blocking-insight',
    ['render-blocking-insight', 'render-blocking-resources'],
  ],
];

function collectAuditOpportunities(
  canonicalId: LighthouseOpportunityAuditId,
  audit: RawDiagnosticAuditItem | undefined,
  byKey: Map<string, LighthouseOpportunityItem>,
): void {
  if (
    audit === undefined ||
    audit.score === 1 ||
    audit.scoreDisplayMode === 'notApplicable' ||
    audit.scoreDisplayMode === 'error'
  ) {
    return;
  }
  const items = audit.details?.items;
  if (!Array.isArray(items)) return;
  for (const row of items) {
    if (!isObj(row)) continue;
    const url = cleanStr(row.url, 512);
    if (url === null) continue;
    const wastedBytes = roundNonNeg(row.wastedBytes);
    const totalBytes = roundNonNeg(row.totalBytes);
    const wastedMs = roundNonNeg(row.wastedMs);
    const wastedPercent = roundPercent(row.wastedPercent);
    const cacheLifetimeMs = roundNonNeg(row.cacheLifetimeMs);
    const hasImpact =
      (wastedBytes !== null && wastedBytes > 0) ||
      (wastedMs !== null && wastedMs > 0) ||
      (canonicalId === 'render-blocking-insight' &&
        totalBytes !== null &&
        totalBytes > 0);
    if (!hasImpact) continue;
    const entry: LighthouseOpportunityItem = {
      auditId: canonicalId,
      url,
      wastedBytes,
      totalBytes,
      ...(wastedMs !== null ? { wastedMs } : {}),
      ...(wastedPercent !== null ? { wastedPercent } : {}),
      ...(cacheLifetimeMs !== null ? { cacheLifetimeMs } : {}),
    };
    const key = `${canonicalId}|${url}`;
    const prev = byKey.get(key);
    if (
      prev === undefined ||
      opportunityImpactScore(entry) > opportunityImpactScore(prev)
    ) {
      byKey.set(key, entry);
    }
  }
}

/** 提炼 Top 5 优化机会 (`unminified-javascript` / `unused-javascript` / `cache-insight` / `render-blocking-insight`) */
export function extractTopOpportunities(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseOpportunityItem[] {
  const byKey = new Map<string, LighthouseOpportunityItem>();
  for (const [canonicalId, sourceIds] of OPPORTUNITY_AUDIT_SPECS) {
    const id = sourceIds.find((sid) => audits[sid] !== undefined);
    collectAuditOpportunities(
      canonicalId,
      id !== undefined ? audits[id] : undefined,
      byKey,
    );
  }
  return [...byKey.values()]
    .sort(
      (a, b) =>
        opportunityImpactScore(b) - opportunityImpactScore(a) ||
        (b.wastedMs ?? 0) - (a.wastedMs ?? 0) ||
        (b.totalBytes ?? 0) - (a.totalBytes ?? 0) ||
        a.auditId.localeCompare(b.auditId) ||
        a.url.localeCompare(b.url),
    )
    .slice(0, MAX_OPPORTUNITIES);
}

function isLikelyApiToken(token: string): boolean {
  const t = token.trim();
  return (
    t.length >= 2 &&
    t.length <= 80 &&
    /[A-Za-z]/.test(t) &&
    !/^\([^)]*\)$/.test(t) &&
    !VERSION_TOKEN_RE.test(t) &&
    !t.includes('://') &&
    !/^www\./i.test(t) &&
    (t.endsWith('()') || !NON_API_SUFFIX_RE.test(t))
  );
}

function findFirstValidMatch(text: string, pattern: RegExp): string | null {
  for (const m of text.matchAll(pattern)) {
    const candidate = m[1]?.trim();
    if (candidate !== undefined && isLikelyApiToken(candidate)) {
      return candidate;
    }
  }
  return null;
}

function inferDeprecationApi(
  reason: string,
  explicitType: string | null,
): string | null {
  const clean = reason.replace(STRIP_URLS_RE, ' ').trim();
  const direct =
    findFirstValidMatch(clean, BACKTICK_API_GLOBAL_RE) ??
    findFirstValidMatch(clean, DOTTED_API_GLOBAL_RE) ??
    KNOWN_WEB_API_RE.exec(clean)?.[1] ??
    null;
  if (direct !== null) return direct;
  const subject = DEPRECATED_SUBJECT_RE.exec(clean)?.[1];
  if (subject !== undefined && isLikelyApiToken(subject)) return subject.trim();
  return explicitType !== null &&
    explicitType !== 'table' &&
    explicitType !== 'node'
    ? explicitType
    : null;
}

function extractFirstSubItemLink(item: Record<string, unknown>): string | null {
  const sub = isObj(item.subItems) ? item.subItems : null;
  if (sub === null || !Array.isArray(sub.items)) return null;
  for (const entry of sub.items) {
    if (!isObj(entry)) continue;
    const url = cleanStr(entry.url, 512);
    if (url !== null && /^https?:\/\//i.test(url)) return url;
  }
  return null;
}

function auditItems(
  audit: RawDiagnosticAuditItem | undefined,
): readonly Record<string, unknown>[] {
  if (audit === undefined || audit.score === 1) return [];
  return Array.isArray(audit.details?.items) ? audit.details.items : [];
}

/** 提炼 `deprecations` 审计中的具体原因、API 名称与源码位置 */
export function extractDeprecations(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseDeprecationItem[] {
  const out: LighthouseDeprecationItem[] = [];
  const seen = new Set<string>();
  for (const row of auditItems(audits.deprecations)) {
    if (!isObj(row)) continue;
    const reason = cleanStr(row.value ?? row.message ?? row.description, 500);
    if (reason === null) continue;
    const api = inferDeprecationApi(reason, cleanStr(row.type, 120));
    const sourceCodeLocation = extractSourceLocation(
      row.source ?? row.sourceLocation ?? row.sourceCodeLocation,
      row,
    );
    const docsUrl = extractFirstSubItemLink(row);
    const key = `${reason}|${sourceCodeLocation?.url ?? ''}|${sourceCodeLocation?.line ?? ''}|${sourceCodeLocation?.column ?? ''}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({
      reason,
      api,
      sourceCodeLocation,
      ...(docsUrl !== null ? { docsUrl } : {}),
    });
    if (out.length >= MAX_DIAGNOSTIC_ENTRIES) break;
  }
  return out;
}

function inferConsoleErrorApi(reason: string): string | null {
  const clean = reason.replace(STRIP_URLS_RE, ' ').trim();
  const errClass = JS_ERROR_CLASS_RE.exec(clean)?.[1];
  if (errClass !== undefined) return errClass;
  const csp = CSP_DIRECTIVE_RE.exec(clean)?.[1];
  if (csp !== undefined) return `CSP:${csp.trim()}`;
  const perm = PERMISSIONS_POLICY_RE.exec(clean)?.[1];
  if (perm !== undefined) return `Permissions-Policy:${perm.trim()}`;
  return (
    findFirstValidMatch(clean, BACKTICK_API_GLOBAL_RE) ??
    findFirstValidMatch(clean, DOTTED_API_GLOBAL_RE)
  );
}

/** 提炼 `errors-in-console` 审计中的具体原因、来源、错误/API 标识与源码位置 */
export function extractConsoleErrors(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseConsoleErrorItem[] {
  const out: LighthouseConsoleErrorItem[] = [];
  const seen = new Set<string>();
  for (const row of auditItems(audits['errors-in-console'])) {
    if (!isObj(row)) continue;
    const reason = cleanStr(row.description ?? row.text ?? row.message, 500);
    if (reason === null) continue;
    const source = cleanStr(row.source, 64);
    const api = inferConsoleErrorApi(reason);
    const sourceCodeLocation = extractSourceLocation(
      row.sourceLocation ?? row.sourceCodeLocation ?? row.source,
      row,
    );
    const key = `${source ?? ''}|${reason}|${sourceCodeLocation?.url ?? ''}|${sourceCodeLocation?.line ?? ''}|${sourceCodeLocation?.column ?? ''}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({ reason, source, api, sourceCodeLocation });
    if (out.length >= MAX_DIAGNOSTIC_ENTRIES) break;
  }
  return out;
}

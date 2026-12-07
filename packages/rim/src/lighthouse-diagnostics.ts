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
const BACKTICK_API_RE = /`([^`]{1,120})`/;
const DEPRECATED_SUBJECT_RE =
  /^([A-Za-z_][A-Za-z0-9_.()-]*(?:\s+[A-Za-z_][A-Za-z0-9_.()-]*){0,3})\s+(?:is|are|has been|will be)\s+(?:deprecated|removed|not standardized)/i;
const DOTTED_API_RE =
  /\b([A-Za-z_$][A-Za-z0-9_$]*(?:\.[A-Za-z_$][A-Za-z0-9_$]*)+(?:\(\))?)\b/;
const JS_ERROR_CLASS_RE =
  /\b(?:Uncaught\s+)?((?:Type|Reference|Syntax|Range|URI|Eval|Aggregate|DOM|Security|Network|Abort)?Error)\b/;
const CSP_DIRECTIVE_RE = /Content Security Policy directive:\s*"([^"]{1,80})"/i;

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

function roundFinite(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isFinite(v)) return null;
  return Math.round(v);
}

function roundNonNeg(v: unknown): number | null {
  const n = roundFinite(v);
  return n !== null && n >= 0 ? n : null;
}

function roundPercent(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isFinite(v) || v < 0) return null;
  return Math.round(v * 10) / 10;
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

function applyLcpSubpartRow(
  row: Record<string, unknown>,
  acc: LcpPhaseAcc,
): void {
  const rawKey = cleanStr(row.subpart ?? row.phase ?? row.label)?.toLowerCase();
  const dur = roundNonNeg(row.duration ?? row.timing);
  if (rawKey === undefined || dur === null) return;
  if (rawKey === 'timetofirstbyte' || rawKey === 'ttfb') {
    acc.ttfbMs = dur;
  } else if (
    rawKey === 'resourceloaddelay' ||
    rawKey === 'load delay' ||
    rawKey === 'resource load delay'
  ) {
    acc.loadDelayMs = dur;
  } else if (
    rawKey === 'resourceloadduration' ||
    rawKey === 'load time' ||
    rawKey === 'load duration' ||
    rawKey === 'resource load duration'
  ) {
    acc.loadDurationMs = dur;
  } else if (
    rawKey === 'elementrenderdelay' ||
    rawKey === 'render delay' ||
    rawKey === 'element render delay'
  ) {
    acc.renderDelayMs = dur;
  }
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
      if (isObj(item.node)) {
        readNodeFields(item.node, nodeAcc);
      }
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

const OPPORTUNITY_AUDIT_SPECS: ReadonlyArray<{
  readonly canonicalId: LighthouseOpportunityAuditId;
  readonly sourceIds: readonly string[];
}> = [
  {
    canonicalId: 'unminified-javascript',
    sourceIds: ['unminified-javascript'],
  },
  {
    canonicalId: 'unused-javascript',
    sourceIds: ['unused-javascript'],
  },
  {
    canonicalId: 'cache-insight',
    sourceIds: ['cache-insight', 'uses-long-cache-ttl'],
  },
  {
    canonicalId: 'render-blocking-insight',
    sourceIds: ['render-blocking-insight', 'render-blocking-resources'],
  },
];

function collectAuditOpportunities(
  canonicalId: LighthouseOpportunityAuditId,
  audit: RawDiagnosticAuditItem | undefined,
  byKey: Map<string, LighthouseOpportunityItem>,
): void {
  if (audit === undefined) return;
  if (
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
    const dedupKey = `${canonicalId}|${url}`;
    const prev = byKey.get(dedupKey);
    if (
      prev === undefined ||
      opportunityImpactScore(entry) > opportunityImpactScore(prev)
    ) {
      byKey.set(dedupKey, entry);
    }
  }
}

/** 提炼 Top 5 优化机会 (`unminified-javascript` / `unused-javascript` / `cache-insight` / `render-blocking-insight`) */
export function extractTopOpportunities(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseOpportunityItem[] {
  const byKey = new Map<string, LighthouseOpportunityItem>();
  for (const spec of OPPORTUNITY_AUDIT_SPECS) {
    let audit: RawDiagnosticAuditItem | undefined;
    for (const id of spec.sourceIds) {
      if (audits[id] !== undefined) {
        audit = audits[id];
        break;
      }
    }
    collectAuditOpportunities(spec.canonicalId, audit, byKey);
  }
  return [...byKey.values()]
    .sort((a, b) => {
      const impactDiff = opportunityImpactScore(b) - opportunityImpactScore(a);
      if (impactDiff !== 0) return impactDiff;
      const msDiff = (b.wastedMs ?? 0) - (a.wastedMs ?? 0);
      if (msDiff !== 0) return msDiff;
      const bytesDiff = (b.totalBytes ?? 0) - (a.totalBytes ?? 0);
      if (bytesDiff !== 0) return bytesDiff;
      const idDiff = a.auditId.localeCompare(b.auditId);
      if (idDiff !== 0) return idDiff;
      return a.url.localeCompare(b.url);
    })
    .slice(0, MAX_OPPORTUNITIES);
}

function inferDeprecationApi(
  reason: string,
  explicitType: string | null,
): string | null {
  const backtick = BACKTICK_API_RE.exec(reason);
  if (backtick?.[1] !== undefined) return backtick[1].trim();
  const subject = DEPRECATED_SUBJECT_RE.exec(reason);
  if (subject?.[1] !== undefined) return subject[1].trim();
  const dotted = DOTTED_API_RE.exec(reason);
  if (dotted?.[1] !== undefined) return dotted[1].trim();
  if (
    explicitType !== null &&
    explicitType !== 'table' &&
    explicitType !== 'node'
  ) {
    return explicitType;
  }
  return null;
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

/** 提炼 `deprecations` 审计中的具体原因、API 名称与源码位置 */
export function extractDeprecations(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseDeprecationItem[] {
  const audit = audits.deprecations;
  if (audit === undefined || audit.score === 1) return [];
  const items = audit.details?.items;
  if (!Array.isArray(items)) return [];

  const out: LighthouseDeprecationItem[] = [];
  const seen = new Set<string>();
  for (const row of items) {
    if (!isObj(row)) continue;
    const reason = cleanStr(row.value ?? row.message ?? row.description, 500);
    if (reason === null) continue;
    const explicitType = cleanStr(row.type, 120);
    const api = inferDeprecationApi(reason, explicitType);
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
  const errClass = JS_ERROR_CLASS_RE.exec(reason);
  if (errClass?.[1] !== undefined) return errClass[1];
  const csp = CSP_DIRECTIVE_RE.exec(reason);
  if (csp?.[1] !== undefined) return `CSP:${csp[1].trim()}`;
  const backtick = BACKTICK_API_RE.exec(reason);
  if (backtick?.[1] !== undefined) return backtick[1].trim();
  const dotted = DOTTED_API_RE.exec(reason);
  if (dotted?.[1] !== undefined) return dotted[1].trim();
  return null;
}

/** 提炼 `errors-in-console` 审计中的具体原因、来源、错误/API 标识与源码位置 */
export function extractConsoleErrors(
  audits: Readonly<Record<string, RawDiagnosticAuditItem | undefined>>,
): LighthouseConsoleErrorItem[] {
  const audit = audits['errors-in-console'];
  if (audit === undefined || audit.score === 1) return [];
  const items = audit.details?.items;
  if (!Array.isArray(items)) return [];

  const out: LighthouseConsoleErrorItem[] = [];
  const seen = new Set<string>();
  for (const row of items) {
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
    out.push({
      reason,
      source,
      api,
      sourceCodeLocation,
    });
    if (out.length >= MAX_DIAGNOSTIC_ENTRIES) break;
  }
  return out;
}

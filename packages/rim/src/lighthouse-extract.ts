/**
 * Lighthouse 配置构造与单趟零拷贝 LHR 摘要提取纯函数 (`lighthouse-extract.ts`)。
 * 严格保留缺失类别得分为 `null` (防 `--strict` 假绿), 支持按路由规整报告文件名与豁免标签。
 */
import {
  extractConsoleErrors,
  extractDeprecations,
  extractLcpElement,
  extractTopOpportunities,
} from './lighthouse-diagnostics.ts';
import { sanitizeLine } from './locale.ts';
import type {
  LighthouseBootupItem,
  LighthouseFinding,
  LighthouseLongTask,
  LighthouseMainThreadItem,
  LighthousePreset,
  LighthousePresetSummary,
  WaiverRule,
} from './types.ts';
import { matchWaiver } from './waivers.ts';

export const LIGHTHOUSE_CATEGORIES = [
  'performance',
  'accessibility',
  'best-practices',
  'seo',
] as const;

interface RawAuditItem {
  readonly id?: string;
  readonly title?: string;
  readonly score?: number | null;
  readonly scoreDisplayMode?: string;
  readonly errorMessage?: string;
  readonly displayValue?: string;
  readonly numericValue?: number;
  readonly details?: {
    readonly type?: string;
    readonly items?: readonly Record<string, unknown>[];
  };
}

/** 构造 Mobile / Desktop 档位 Lighthouse 配置 (纯函数) */
export function buildLighthouseConfig(
  preset: LighthousePreset,
  cpuSlowdown: number | null,
): Record<string, unknown> {
  if (preset === 'desktop') {
    return {
      extends: 'lighthouse:default',
      settings: {
        formFactor: 'desktop',
        screenEmulation: {
          mobile: false,
          width: 1350,
          height: 940,
          deviceScaleFactor: 1,
          disabled: false,
        },
        throttling: {
          rttMs: 40,
          throughputKbps: 10240,
          cpuSlowdownMultiplier: cpuSlowdown ?? 1,
          requestLatencyMs: 0,
          downloadThroughputKbps: 0,
          uploadThroughputKbps: 0,
        },
      },
    };
  }
  return {
    extends: 'lighthouse:default',
    settings: {
      formFactor: 'mobile',
      ...(cpuSlowdown !== null
        ? {
            throttling: {
              rttMs: 150,
              throughputKbps: 1638.4,
              cpuSlowdownMultiplier: cpuSlowdown,
              requestLatencyMs: 562.5,
              downloadThroughputKbps: 1474.56,
              uploadThroughputKbps: 675,
            },
          }
        : {}),
    },
  };
}

/** 将路由路径规整为安全报告文件名前缀片段 (如 '/en' -> 'en', '/bridge/' -> 'bridge') */
export function toRouteReportSlug(route: string): string {
  const cleaned = route
    .trim()
    .replace(/^\/+|\/+$/g, '')
    .replace(/[^a-zA-Z0-9_-]+/g, '-');
  return cleaned === '' ? 'root' : cleaned;
}

/**
 * 单趟轻量提取 Lighthouse LHR 摘要 (纯函数, 0 深拷贝)。
 * 严格保留缺失类别得分为 `null`, 确保 `--strict` 绝不会把缺失得分误判为通过。
 */
export function extractLighthouseSummary(input: {
  lhr: Record<string, unknown>;
  preset: LighthousePreset;
  route?: string;
  url?: string;
  elapsedMs: number;
  htmlPath?: string;
  jsonPath?: string;
  waivers?: readonly WaiverRule[];
}): LighthousePresetSummary {
  const { lhr, preset, elapsedMs, htmlPath, jsonPath, waivers } = input;
  const categories = (lhr.categories ?? {}) as Record<
    string,
    { score?: unknown } | undefined
  >;
  const scores: Record<string, number | null> = {};
  for (const key of LIGHTHOUSE_CATEGORIES) {
    const rawScore = categories[key]?.score;
    scores[key] =
      typeof rawScore === 'number' && Number.isFinite(rawScore)
        ? Math.round(rawScore * 100)
        : null;
  }

  const audits = (lhr.audits ?? {}) as Record<string, RawAuditItem | undefined>;
  const longTaskAudit = audits['long-tasks'];
  const longTasksAuditPresent =
    longTaskAudit !== undefined &&
    longTaskAudit.scoreDisplayMode !== 'error' &&
    longTaskAudit.errorMessage === undefined;
  const rawLongTasks = Array.isArray(longTaskAudit?.details?.items)
    ? longTaskAudit.details.items
    : [];
  const longTasks: LighthouseLongTask[] = [];
  for (const item of rawLongTasks) {
    longTasks.push({
      url: sanitizeLine(String(item.url ?? 'Unattributable')),
      startMs: Math.round(Number(item.startTime ?? 0)),
      durationMs: Math.round(Number(item.duration ?? 0)),
    });
  }

  const mtItems = Array.isArray(
    audits['mainthread-work-breakdown']?.details?.items,
  )
    ? audits['mainthread-work-breakdown']!.details!.items!
    : [];
  const mainThreadTop: LighthouseMainThreadItem[] = [];
  for (const item of mtItems) {
    const dur = Number(item.duration ?? 0);
    if (dur < 5) continue;
    mainThreadTop.push({
      groupLabel: sanitizeLine(String(item.groupLabel ?? '')),
      durationMs: Math.round(dur),
    });
    if (mainThreadTop.length >= 6) break;
  }

  const bootItems = Array.isArray(audits['bootup-time']?.details?.items)
    ? audits['bootup-time']!.details!.items!
    : [];
  const bootupTop: LighthouseBootupItem[] = [];
  const bootLimit = Math.min(5, bootItems.length);
  for (let i = 0; i < bootLimit; i += 1) {
    const item = bootItems[i]!;
    bootupTop.push({
      url: sanitizeLine(String(item.url ?? '')),
      totalMs: Math.round(Number(item.total ?? 0)),
      scriptingMs: Math.round(Number(item.scripting ?? 0)),
    });
  }

  const findings: LighthouseFinding[] = [];
  const passedAuditIds: string[] = [];
  for (const id in audits) {
    if (!Object.hasOwn(audits, id)) continue;
    const audit = audits[id];
    if (audit === undefined) continue;
    const score = typeof audit.score === 'number' ? audit.score : null;
    const mode = audit.scoreDisplayMode;
    const isFail =
      score !== null &&
      score < 1 &&
      mode !== 'manual' &&
      mode !== 'notApplicable' &&
      mode !== 'informative';
    const isLongTaskWarn = id === 'long-tasks' && longTasks.length > 0;
    const isPass =
      (score === 1 &&
        mode !== 'manual' &&
        mode !== 'notApplicable' &&
        mode !== 'error') ||
      (id === 'long-tasks' && longTasksAuditPresent && longTasks.length === 0);
    if (isFail || isLongTaskWarn) {
      const matched = matchWaiver(waivers, id, 'perf');
      findings.push({
        id,
        title: sanitizeLine(String(audit.title ?? id)),
        score,
        displayValue: sanitizeLine(String(audit.displayValue ?? '')),
        ...(matched !== undefined
          ? { waived: true, waiverReason: matched.reason }
          : {}),
      });
    } else if (isPass) {
      passedAuditIds.push(id);
    }
  }
  findings.sort((a, b) => (a.score ?? 1) - (b.score ?? 1));

  const tbtNum = audits['total-blocking-time']?.numericValue;
  const clsNum = audits['cumulative-layout-shift']?.numericValue;
  const ttfbNum = audits['server-response-time']?.numericValue;
  const rawErr = lhr.runtimeError as
    { code?: unknown; message?: unknown } | undefined;
  const runtimeError =
    rawErr !== undefined &&
    (typeof rawErr.message === 'string' || typeof rawErr.code === 'string') &&
    rawErr.code !== 'NO_ERROR'
      ? {
          ...(typeof rawErr.code === 'string' ? { code: rawErr.code } : {}),
          message: sanitizeLine(
            String(rawErr.message ?? rawErr.code ?? 'Runtime error'),
          ),
        }
      : undefined;

  const lcpElement = extractLcpElement(audits);
  const opportunities = extractTopOpportunities(audits);
  const deprecations = extractDeprecations(audits);
  const consoleErrors = extractConsoleErrors(audits);

  return {
    preset,
    ...(input.route !== undefined ? { route: input.route } : {}),
    ...(input.url !== undefined ? { url: input.url } : {}),
    scores,
    metrics: {
      fcp: sanitizeLine(audits['first-contentful-paint']?.displayValue ?? '-'),
      lcp: sanitizeLine(
        audits['largest-contentful-paint']?.displayValue ?? '-',
      ),
      tbt: sanitizeLine(audits['total-blocking-time']?.displayValue ?? '-'),
      tbtMs:
        typeof tbtNum === 'number' && Number.isFinite(tbtNum)
          ? Math.round(tbtNum)
          : null,
      cls: sanitizeLine(audits['cumulative-layout-shift']?.displayValue ?? '-'),
      clsValue:
        typeof clsNum === 'number' && Number.isFinite(clsNum) ? clsNum : null,
      si: sanitizeLine(audits['speed-index']?.displayValue ?? '-'),
      ttfb: sanitizeLine(audits['server-response-time']?.displayValue ?? '-'),
      ttfbMs:
        typeof ttfbNum === 'number' && Number.isFinite(ttfbNum)
          ? Math.round(ttfbNum)
          : null,
    },
    longTasks,
    longTasksAuditPresent,
    mainThreadTop,
    bootupTop,
    findings,
    ...(lcpElement !== undefined ? { lcpElement } : {}),
    opportunities,
    deprecations,
    consoleErrors,
    ...(passedAuditIds.length > 0 ? { passedAuditIds } : {}),
    ...(runtimeError !== undefined ? { runtimeError } : {}),
    ...(htmlPath !== undefined ? { htmlPath } : {}),
    ...(jsonPath !== undefined ? { jsonPath } : {}),
    elapsedMs,
  };
}

/**
 * 进程内懒加载可编程 Lighthouse 审计引擎 (`lighthouse-gate.ts`, ADR 0033)。
 * - 零全局前置安装: 随包锁定 `lighthouse@13.7.0`, 仅在运行审计时动态 `import('lighthouse')` 并缓存;
 * - 极速单趟 LHR 摘要提取: 保留缺失类别为 `null` (防假绿), 同步提取六大指标、长任务、主线程拆解、脚本启动与扣分项;
 * - 测试与集成方可通过 `deps.lighthouseRunner` 完全离线注入。
 */
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { writeTextFile } from './runtime.ts';
import type {
  LighthouseBootupItem,
  LighthouseFinding,
  LighthouseLongTask,
  LighthouseMainThreadItem,
  LighthousePreset,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
} from './types.ts';

type ProgrammaticLighthouseFn = (
  url: string,
  flags?: Record<string, unknown>,
  config?: Record<string, unknown>,
) => Promise<
  | {
      lhr: Record<string, unknown>;
      report: string | string[];
    }
  | undefined
>;

let cachedLighthouseFn: ProgrammaticLighthouseFn | null = null;

/** 探测内置/项目可编程 lighthouse 包版本与落盘路径 (供 `site-gate doctor` 只读体检) */
export function probeLighthousePackage(cwd: string = process.cwd()): {
  available: boolean;
  version: string | null;
  resolvedPath: string | null;
  error?: string;
} {
  const candidates: Array<() => string> = [
    () => createRequire(import.meta.url).resolve('lighthouse/package.json'),
    () =>
      createRequire(join(resolve(cwd), 'package.json')).resolve(
        'lighthouse/package.json',
      ),
  ];
  for (const probe of candidates) {
    try {
      const pkgPath = probe();
      if (!existsSync(pkgPath)) continue;
      const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
        version?: unknown;
      };
      return {
        available: true,
        version: typeof parsed.version === 'string' ? parsed.version : null,
        resolvedPath: dirname(pkgPath),
      };
    } catch {
      // 尝试下一个解析锚点
    }
  }
  return {
    available: false,
    version: null,
    resolvedPath: null,
    error: 'lighthouse package could not be resolved',
  };
}

/** 懒加载并缓存官方可编程 `lighthouse` 模块 (同进程多档位仅加载 1 次) */
export async function loadLighthouseFn(
  cwd: string,
  locale: SiteGateLocale,
): Promise<ProgrammaticLighthouseFn> {
  if (cachedLighthouseFn !== null) return cachedLighthouseFn;

  try {
    const mod = (await import('lighthouse')) as {
      default?: ProgrammaticLighthouseFn;
    };
    if (typeof mod.default === 'function') {
      cachedLighthouseFn = mod.default;
      return cachedLighthouseFn;
    }
  } catch {
    // 回退到工作区/调用目录 node_modules 解析
  }

  try {
    const req = createRequire(join(resolve(cwd), 'package.json'));
    const entryPath = req.resolve('lighthouse');
    const mod = (await import(pathToFileURL(entryPath).href)) as {
      default?: ProgrammaticLighthouseFn;
    };
    if (typeof mod.default === 'function') {
      cachedLighthouseFn = mod.default;
      return cachedLighthouseFn;
    }
  } catch (error) {
    throw new SiteGateError(
      'LIGHTHOUSE_UNAVAILABLE',
      sgT(
        locale,
        `未能加载可编程 lighthouse 依赖包, 请重新安装 @iyowei/site-gate-cli (${sanitizeLine(error instanceof Error ? error.message : String(error))})`,
        `Failed to load programmatic lighthouse dependency; reinstall @iyowei/site-gate-cli (${sanitizeLine(error instanceof Error ? error.message : String(error))})`,
      ),
      undefined,
      error,
    );
  }

  throw new SiteGateError(
    'LIGHTHOUSE_UNAVAILABLE',
    sgT(
      locale,
      '加载到的 lighthouse 模块缺少默认导出函数',
      'Loaded lighthouse module is missing its default runner export',
    ),
  );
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

interface RawAuditItem {
  readonly id?: string;
  readonly title?: string;
  readonly score?: number | null;
  readonly scoreDisplayMode?: string;
  readonly errorMessage?: string;
  readonly displayValue?: string;
  readonly numericValue?: number;
  readonly details?: { readonly items?: readonly Record<string, unknown>[] };
}

const CATEGORIES = [
  'performance',
  'accessibility',
  'best-practices',
  'seo',
] as const;

/**
 * 单趟轻量提取 Lighthouse LHR 摘要 (纯函数, 0 深拷贝)。
 * 严格保留缺失类别得分为 `null`, 确保 `--strict` 绝不会把缺失得分误判为通过。
 */
export function extractLighthouseSummary(input: {
  lhr: Record<string, unknown>;
  preset: LighthousePreset;
  elapsedMs: number;
  htmlPath?: string;
  jsonPath?: string;
}): LighthousePresetSummary {
  const { lhr, preset, elapsedMs, htmlPath, jsonPath } = input;
  const categories = (lhr.categories ?? {}) as Record<
    string,
    { score?: unknown } | undefined
  >;
  const scores: Record<string, number | null> = {};
  for (const key of CATEGORIES) {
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
    if (isFail || isLongTaskWarn) {
      findings.push({
        id,
        title: sanitizeLine(String(audit.title ?? id)),
        score,
        displayValue: sanitizeLine(String(audit.displayValue ?? '')),
      });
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

  return {
    preset,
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
    ...(runtimeError !== undefined ? { runtimeError } : {}),
    ...(htmlPath !== undefined ? { htmlPath } : {}),
    ...(jsonPath !== undefined ? { jsonPath } : {}),
    elapsedMs,
  };
}

/** 默认进程内可编程 Lighthouse 执行器 */
export async function defaultLighthouseRunner(
  input: LighthouseRunnerInput,
  cwd: string,
): Promise<LighthouseRunnerOutput> {
  const lighthouse = await loadLighthouseFn(cwd, input.locale);
  const result = await lighthouse(
    input.url,
    {
      port: input.port,
      output: input.writeReports ? ['html', 'json'] : ['json'],
      logLevel: 'error',
      locale: input.locale,
      onlyCategories: [...CATEGORIES],
    },
    buildLighthouseConfig(input.preset, input.cpuSlowdown),
  );
  if (result === undefined || result.lhr === undefined) {
    throw new SiteGateError(
      'LIGHTHOUSE_FAILED',
      sgT(
        input.locale,
        `Lighthouse (${input.preset}) 未返回有效结果`,
        `Lighthouse (${input.preset}) did not return a valid result`,
      ),
    );
  }
  const reports = Array.isArray(result.report)
    ? result.report
    : [result.report];
  return {
    lhr: result.lhr,
    ...(input.writeReports && typeof reports[0] === 'string'
      ? { htmlReport: reports[0] }
      : {}),
    ...(input.writeReports && typeof reports[1] === 'string'
      ? { jsonReport: reports[1] }
      : {}),
  };
}

async function raceWithAbort<T>(
  promise: Promise<T>,
  signal: AbortSignal | undefined,
  locale: SiteGateLocale,
): Promise<T> {
  if (signal === undefined) return await promise;
  if (signal.aborted) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, 'Lighthouse 审计已取消', 'Lighthouse audit cancelled'),
    );
  }
  let onAbort: (() => void) | undefined;
  const abortPromise = new Promise<never>((_resolve, reject) => {
    onAbort = () => {
      reject(
        new SiteGateError(
          'CANCELLED',
          sgT(locale, 'Lighthouse 审计已取消', 'Lighthouse audit cancelled'),
        ),
      );
    };
    signal.addEventListener('abort', onAbort, { once: true });
  });
  try {
    return await Promise.race([promise, abortPromise]);
  } finally {
    if (onAbort !== undefined) {
      signal.removeEventListener('abort', onAbort);
    }
  }
}

/** 执行单个档位 Lighthouse 审计并按需写入 HTML/JSON 报告 */
export async function runLighthousePresetAudit(options: {
  url: string;
  port: number;
  preset: LighthousePreset;
  cpuSlowdown: number | null;
  outDir: string;
  writeReports: boolean;
  cwd: string;
  locale: SiteGateLocale;
  signal?: AbortSignal;
  runner?: (input: LighthouseRunnerInput) => Promise<LighthouseRunnerOutput>;
}): Promise<LighthousePresetSummary> {
  const startedAt = performance.now();
  const runInput: LighthouseRunnerInput = {
    url: options.url,
    port: options.port,
    preset: options.preset,
    locale: options.locale,
    cpuSlowdown: options.cpuSlowdown,
    writeReports: options.writeReports,
    signal: options.signal,
  };

  const outPromise =
    options.runner !== undefined
      ? options.runner(runInput)
      : defaultLighthouseRunner(runInput, options.cwd);
  const out = await raceWithAbort(outPromise, options.signal, options.locale);

  let htmlPath: string | undefined;
  let jsonPath: string | undefined;
  if (options.writeReports) {
    const absOutDir = resolve(options.cwd, options.outDir);
    if (out.htmlReport !== undefined) {
      htmlPath = join(absOutDir, `report-${options.preset}.html`);
      await writeTextFile(htmlPath, out.htmlReport);
    }
    if (out.jsonReport !== undefined) {
      jsonPath = join(absOutDir, `report-${options.preset}.json`);
      await writeTextFile(jsonPath, out.jsonReport);
    }
  }

  const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));
  return extractLighthouseSummary({
    lhr: out.lhr,
    preset: options.preset,
    elapsedMs,
    htmlPath,
    jsonPath,
  });
}

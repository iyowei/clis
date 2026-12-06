/**
 * `perf` 浏览器渲染与 Lighthouse 性能统一探针 (`probe-perf.ts`)。
 * - 默认使用随包内置的 `lighthouse@13.7.0` 懒加载引擎, 支持 Mobile / Desktop 双档、多路由、`--cold-gpu`、`--cpu-slowdown` 与 `waivers[]` 豁免;
 * - 预留 `PerfRunnerAdapter` 扩展接口 (`deps.perfAdapter`), 便于接入 `sitespeed.io` / `Browsertime`。
 */
import { launchChrome } from './chrome.ts';
import { SiteGateError } from './errors.ts';
import {
  loadLighthouseFn,
  runLighthousePresetAudit,
} from './lighthouse-gate.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import { resolveSameOriginUrl } from './runtime.ts';
import type {
  ChromeSession,
  DeviceMode,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
  LighthouseThresholds,
  PerfRunnerAdapter,
  ProbeFinding,
  ProbeResult,
  ProbeStatus,
  RunSiteGateOptions,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

export interface PerfProbeOutput {
  readonly probe: ProbeResult;
  readonly status: 'pass' | 'warn' | 'fail' | 'skip';
  readonly reason?: string;
  readonly summaries: readonly LighthousePresetSummary[];
}

const CAT_CHECKS: ReadonlyArray<{
  readonly lhrKey: string;
  readonly thresholdKey: keyof Pick<
    LighthouseThresholds,
    'performance' | 'accessibility' | 'bestPractices' | 'seo'
  >;
}> = [
  { lhrKey: 'performance', thresholdKey: 'performance' },
  { lhrKey: 'accessibility', thresholdKey: 'accessibility' },
  { lhrKey: 'best-practices', thresholdKey: 'bestPractices' },
  { lhrKey: 'seo', thresholdKey: 'seo' },
];

function checkAborted(
  signal: AbortSignal | undefined,
  locale: SiteGateLocale,
): void {
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '性能探针执行已取消', 'Performance probe cancelled'),
    );
  }
}

function buildPerfFindings(
  summaries: readonly LighthousePresetSummary[],
  thresholds: LighthouseThresholds,
  waivers: readonly WaiverRule[] | undefined,
  locale: SiteGateLocale,
): ProbeFinding[] {
  const rawFindings: ProbeFinding[] = [];
  for (const s of summaries) {
    if (s.runtimeError !== undefined) {
      rawFindings.push({
        id: `perf:${s.preset}:runtime`,
        probe: 'perf',
        status: 'FAIL',
        title: `${s.preset} runtimeError (${s.runtimeError.code ?? 'ERROR'}): ${s.runtimeError.message}`,
        device: s.preset,
        route: s.route,
      });
    }
    for (const cat of CAT_CHECKS) {
      const score = s.scores[cat.lhrKey];
      const minVal = thresholds[cat.thresholdKey];
      if (score === null || score === undefined || !Number.isFinite(score)) {
        rawFindings.push({
          id: `perf:${s.preset}:${cat.lhrKey}`,
          probe: 'perf',
          status: 'SKIP',
          title: sgT(
            locale,
            `${s.preset} ${cat.lhrKey} 得分缺失 (null)`,
            `${s.preset} ${cat.lhrKey} score missing (null)`,
          ),
          value: null,
          threshold: minVal,
          device: s.preset,
          route: s.route,
        });
      } else {
        rawFindings.push({
          id: `perf:${s.preset}:${cat.lhrKey}`,
          probe: 'perf',
          status: score < minVal ? 'FAIL' : 'PASS',
          title: `${s.preset} ${cat.lhrKey}=${score} ${score < minVal ? '<' : '>='} ${minVal}`,
          value: score,
          threshold: minVal,
          device: s.preset,
          route: s.route,
        });
      }
    }
    if (!s.longTasksAuditPresent) {
      rawFindings.push({
        id: `perf:${s.preset}:long-tasks`,
        probe: 'perf',
        status: 'SKIP',
        title: `${s.preset} long-tasks audit missing`,
        device: s.preset,
        route: s.route,
      });
    } else {
      const over = s.longTasks.length > thresholds.maxLongTasks;
      rawFindings.push({
        id: `perf:${s.preset}:long-tasks`,
        probe: 'perf',
        status: over ? 'FAIL' : 'PASS',
        title: `${s.preset} long-tasks=${s.longTasks.length} ${over ? '>' : '<='} ${thresholds.maxLongTasks}`,
        value: s.longTasks.length,
        threshold: thresholds.maxLongTasks,
        device: s.preset,
        route: s.route,
      });
    }
    if (thresholds.maxTbtMs !== undefined) {
      if (s.metrics.tbtMs === null) {
        rawFindings.push({
          id: `perf:${s.preset}:tbt`,
          probe: 'perf',
          status: 'SKIP',
          title: `${s.preset} tbtMs is missing`,
          value: null,
          threshold: thresholds.maxTbtMs,
          device: s.preset,
          route: s.route,
        });
      } else {
        const over = s.metrics.tbtMs > thresholds.maxTbtMs;
        rawFindings.push({
          id: `perf:${s.preset}:tbt`,
          probe: 'perf',
          status: over ? 'FAIL' : 'PASS',
          title: `${s.preset} tbt=${s.metrics.tbtMs}ms ${over ? '>' : '<='} ${thresholds.maxTbtMs}ms`,
          value: s.metrics.tbtMs,
          threshold: thresholds.maxTbtMs,
          device: s.preset,
          route: s.route,
        });
      }
    }
    if (thresholds.maxCls !== undefined) {
      if (s.metrics.clsValue === null) {
        rawFindings.push({
          id: `perf:${s.preset}:cls`,
          probe: 'perf',
          status: 'SKIP',
          title: `${s.preset} cls is missing`,
          value: null,
          threshold: thresholds.maxCls,
          device: s.preset,
          route: s.route,
        });
      } else {
        const over = s.metrics.clsValue > thresholds.maxCls;
        rawFindings.push({
          id: `perf:${s.preset}:cls`,
          probe: 'perf',
          status: over ? 'FAIL' : 'PASS',
          title: `${s.preset} cls=${s.metrics.clsValue} ${over ? '>' : '<='} ${thresholds.maxCls}`,
          value: s.metrics.clsValue,
          threshold: thresholds.maxCls,
          device: s.preset,
          route: s.route,
        });
      }
    }
    for (const lf of s.findings) {
      if (lf.waived === true) {
        rawFindings.push({
          id: lf.id,
          probe: 'perf',
          status: 'WAIVED',
          title: `${s.preset} ${lf.id}: ${lf.title}`,
          waiverReason: lf.waiverReason,
          device: s.preset,
          route: s.route,
        });
      }
    }
  }
  return applyWaiversToFindings(rawFindings, waivers);
}

function toLegacyStatus(status: ProbeStatus): 'pass' | 'warn' | 'fail' {
  if (status === 'FAIL') return 'fail';
  if (status === 'WARN') return 'warn';
  return 'pass';
}

/** 运行统一 `perf` 探针 (跨路由 × 设备档位执行 Lighthouse 或可插拔 PerfRunnerAdapter) */
export async function runPerfProbe(options: {
  readonly targetUrl: string;
  readonly routes: readonly string[];
  readonly devices: readonly DeviceMode[];
  readonly projectRoot: string;
  readonly chromePath: string;
  readonly coldGpu: boolean;
  readonly cpuSlowdown: number | null;
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly thresholds: LighthouseThresholds;
  readonly waivers?: readonly WaiverRule[];
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly onProgress?: RunSiteGateOptions['onProgress'];
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly lighthouseRunner?: (
    input: LighthouseRunnerInput,
  ) => Promise<LighthouseRunnerOutput>;
  readonly perfAdapter?: PerfRunnerAdapter;
}): Promise<PerfProbeOutput> {
  const startedAt = performance.now();
  const {
    targetUrl,
    routes,
    devices,
    projectRoot,
    chromePath,
    coldGpu,
    cpuSlowdown,
    outDir,
    writeReports,
    thresholds,
    waivers,
    timeoutMs,
    locale,
    signal,
    onProgress,
  } = options;

  if (devices.length === 0) {
    const reason = sgT(
      locale,
      '未配置任何设备档位 (mobile / desktop)',
      'No device profiles configured (mobile / desktop)',
    );
    return {
      probe: {
        id: 'perf',
        status: 'SKIP',
        durationMs: 0,
        metrics: {},
        findings: [],
        evidence: { adapter: options.perfAdapter?.name ?? 'lighthouse' },
        reason,
      },
      status: 'skip',
      reason,
      summaries: [],
    };
  }

  const parsedTarget = new URL(targetUrl);
  const effectiveRoutes =
    routes.length > 0
      ? routes
      : [`${parsedTarget.pathname}${parsedTarget.search}` || '/'];
  const multiRoute = effectiveRoutes.length > 1;
  const launchFn = options.launchChromeFn ?? launchChrome;
  const summaries: LighthousePresetSummary[] = [];

  const lhWarmup =
    options.perfAdapter === undefined && options.lighthouseRunner === undefined
      ? loadLighthouseFn(projectRoot, locale).catch(() => {})
      : null;

  for (const route of effectiveRoutes) {
    const routeUrl =
      effectiveRoutes.length === 1 &&
      (route === parsedTarget.pathname ||
        route === `${parsedTarget.pathname}${parsedTarget.search}`)
        ? targetUrl
        : resolveSameOriginUrl(parsedTarget.origin, route, locale, 'route');

    for (const device of devices) {
      checkAborted(signal, locale);
      onProgress?.({
        phase: 'perf',
        detail: sgT(
          locale,
          `运行 Lighthouse (${device}${multiRoute ? ` ${route}` : ''})`,
          `Running Lighthouse (${device}${multiRoute ? ` ${route}` : ''})`,
        ),
      });

      if (options.perfAdapter !== undefined) {
        const out = await options.perfAdapter.run({
          url: routeUrl,
          route,
          device,
          chromePath,
          coldGpu,
          cpuSlowdown,
          outDir,
          writeReports,
          timeoutMs,
          locale,
          signal,
        });
        summaries.push(out.summary);
        continue;
      }

      const session = await launchFn({
        chromePath,
        coldGpu,
        timeoutMs: Math.min(timeoutMs, 25_000),
        locale,
        signal,
      });
      try {
        if (lhWarmup !== null) await lhWarmup;
        const summary = await runLighthousePresetAudit({
          url: routeUrl,
          route,
          multiRoute,
          port: session.port,
          preset: device,
          cpuSlowdown,
          outDir,
          writeReports,
          cwd: projectRoot,
          locale,
          waivers,
          signal,
          runner: options.lighthouseRunner,
        });
        summaries.push(summary);
      } finally {
        await session.cleanup();
      }
    }
  }

  const finalFindings = buildPerfFindings(
    summaries,
    thresholds,
    waivers,
    locale,
  );
  const probeStatus = aggregateProbeStatus(finalFindings, 'PASS');
  const mobileSummary = summaries.find((s) => s.preset === 'mobile');
  const desktopSummary = summaries.find((s) => s.preset === 'desktop');

  return {
    probe: {
      id: 'perf',
      status: probeStatus,
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      metrics: {
        runs: summaries.length,
        ...(mobileSummary !== undefined
          ? {
              mobilePerf: mobileSummary.scores.performance,
              mobileA11y: mobileSummary.scores.accessibility,
              mobileBp: mobileSummary.scores['best-practices'],
              mobileSeo: mobileSummary.scores.seo,
              mobileLongTasks: mobileSummary.longTasks.length,
              mobileTbtMs: mobileSummary.metrics.tbtMs,
              mobileCls: mobileSummary.metrics.clsValue,
            }
          : {}),
        ...(desktopSummary !== undefined
          ? {
              desktopPerf: desktopSummary.scores.performance,
              desktopA11y: desktopSummary.scores.accessibility,
              desktopBp: desktopSummary.scores['best-practices'],
              desktopSeo: desktopSummary.scores.seo,
              desktopLongTasks: desktopSummary.longTasks.length,
              desktopTbtMs: desktopSummary.metrics.tbtMs,
              desktopCls: desktopSummary.metrics.clsValue,
            }
          : {}),
      },
      findings: finalFindings,
      evidence: {
        adapter: options.perfAdapter?.name ?? 'lighthouse',
        coldGpu,
        cpuSlowdown,
        routes: effectiveRoutes,
        devices,
      },
    },
    status: toLegacyStatus(probeStatus),
    summaries,
  };
}

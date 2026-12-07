/**
 * `perf` 浏览器渲染与 Lighthouse 性能统一探针 (`probe-perf.ts`)。
 * - 默认使用随包内置的 `lighthouse@13.7.0` 懒加载引擎, 支持 Mobile / Desktop 双档、多路由、`--cold-gpu`、`--cpu-slowdown` 与 `waivers[]` 豁免;
 * - 预留 `PerfRunnerAdapter` 扩展接口 (`deps.perfAdapter`), 便于接入 `sitespeed.io` / `Browsertime`。
 */
import { launchChrome } from './chrome.ts';
import { RimError } from './errors.ts';
import {
  loadLighthouseFn,
  runLighthousePresetAudit,
} from './lighthouse-gate.ts';
import { type RimLocale, rimT } from './locale.ts';
import {
  DEFAULT_NOISE_RETRIES,
  buildPerfFindings,
  runWithPerfStabilization,
} from './perf-stabilize.ts';
import { resolveSameOriginUrl } from './runtime.ts';
import type {
  ChromeSession,
  DeviceMode,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
  LighthouseThresholds,
  PerfRunnerAdapter,
  ProbeResult,
  ProbeStatus,
  RunRimOptions,
  SiteProfile,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus } from './waivers.ts';

export interface PerfProbeOutput {
  readonly probe: ProbeResult;
  readonly status: 'pass' | 'warn' | 'fail' | 'skip';
  readonly reason?: string;
  readonly summaries: readonly LighthousePresetSummary[];
}

function checkAborted(
  signal: AbortSignal | undefined,
  locale: RimLocale,
): void {
  if (signal?.aborted === true) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '性能探针执行已取消', 'Performance probe cancelled'),
    );
  }
}

function toLegacyStatus(status: ProbeStatus): 'pass' | 'warn' | 'fail' {
  if (status === 'FAIL') return 'fail';
  if (status === 'WARN') return 'warn';
  return 'pass';
}

async function runSinglePerfAttempt(input: {
  readonly routeUrl: string;
  readonly route: string;
  readonly multiRoute: boolean;
  readonly device: DeviceMode;
  readonly chromePath: string;
  readonly coldGpu: boolean;
  readonly cpuSlowdown: number | null;
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly projectRoot: string;
  readonly waivers?: readonly WaiverRule[];
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly lhWarmup: Promise<unknown> | null;
  readonly launchFn: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly lighthouseRunner?: (
    input: LighthouseRunnerInput,
  ) => Promise<LighthouseRunnerOutput>;
  readonly perfAdapter?: PerfRunnerAdapter;
}): Promise<LighthousePresetSummary> {
  checkAborted(input.signal, input.locale);
  if (input.perfAdapter !== undefined) {
    const out = await input.perfAdapter.run({
      url: input.routeUrl,
      route: input.route,
      device: input.device,
      chromePath: input.chromePath,
      coldGpu: input.coldGpu,
      cpuSlowdown: input.cpuSlowdown,
      outDir: input.outDir,
      writeReports: input.writeReports,
      timeoutMs: input.timeoutMs,
      locale: input.locale,
      signal: input.signal,
    });
    return out.summary;
  }
  const session = await input.launchFn({
    chromePath: input.chromePath,
    coldGpu: input.coldGpu,
    timeoutMs: Math.min(input.timeoutMs, 25_000),
    locale: input.locale,
    signal: input.signal,
  });
  try {
    if (input.lhWarmup !== null) await input.lhWarmup;
    return await runLighthousePresetAudit({
      url: input.routeUrl,
      route: input.route,
      multiRoute: input.multiRoute,
      port: session.port,
      preset: input.device,
      cpuSlowdown: input.cpuSlowdown,
      outDir: input.outDir,
      writeReports: input.writeReports,
      cwd: input.projectRoot,
      locale: input.locale,
      waivers: input.waivers,
      signal: input.signal,
      runner: input.lighthouseRunner,
    });
  } finally {
    await session.cleanup();
  }
}

function buildPerfMetrics(
  summaries: readonly LighthousePresetSummary[],
): Record<string, unknown> {
  const mobile = summaries.find((s) => s.preset === 'mobile');
  const desktop = summaries.find((s) => s.preset === 'desktop');
  const pick = (
    prefix: 'mobile' | 'desktop',
    s: LighthousePresetSummary | undefined,
  ): Record<string, unknown> =>
    s === undefined
      ? {}
      : {
          [`${prefix}Perf`]: s.scores.performance,
          [`${prefix}A11y`]: s.scores.accessibility,
          [`${prefix}Bp`]: s.scores['best-practices'],
          [`${prefix}Seo`]: s.scores.seo,
          [`${prefix}LongTasks`]: s.longTasks.length,
          [`${prefix}TbtMs`]: s.metrics.tbtMs,
          [`${prefix}Cls`]: s.metrics.clsValue,
        };
  return {
    runs: summaries.length,
    ...pick('mobile', mobile),
    ...pick('desktop', desktop),
  };
}

export interface RunPerfProbeOptions {
  readonly targetUrl: string;
  readonly routes: readonly string[];
  readonly devices: readonly DeviceMode[];
  readonly projectRoot: string;
  readonly chromePath: string;
  readonly coldGpu: boolean;
  readonly cpuSlowdown: number | null;
  readonly noiseRetries?: number;
  readonly activeRules?: readonly string[];
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly thresholds: LighthouseThresholds;
  readonly deviceThresholds?: Readonly<
    Record<DeviceMode, LighthouseThresholds>
  >;
  readonly siteProfile?: SiteProfile;
  readonly waivers?: readonly WaiverRule[];
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly onProgress?: RunRimOptions['onProgress'];
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly lighthouseRunner?: (
    input: LighthouseRunnerInput,
  ) => Promise<LighthouseRunnerOutput>;
  readonly perfAdapter?: PerfRunnerAdapter;
}

/** 运行统一 `perf` 探针 (跨路由 × 设备档位执行 Lighthouse 或可插拔 PerfRunnerAdapter) */
export async function runPerfProbe(
  options: RunPerfProbeOptions,
): Promise<PerfProbeOutput> {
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
    deviceThresholds,
    siteProfile,
    waivers,
    timeoutMs,
    locale,
    signal,
    onProgress,
  } = options;

  if (devices.length === 0) {
    const reason = rimT(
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
  const noiseRetries = options.noiseRetries ?? DEFAULT_NOISE_RETRIES;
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
        detail: rimT(
          locale,
          `运行 Lighthouse (${device}${multiRoute ? ` ${route}` : ''})`,
          `Running Lighthouse (${device}${multiRoute ? ` ${route}` : ''})`,
        ),
      });

      const devThresholds = deviceThresholds?.[device] ?? thresholds;
      const summary = await runWithPerfStabilization({
        noiseRetries,
        thresholds: devThresholds,
        waivers,
        activeRules: options.activeRules,
        runAttempt: () =>
          runSinglePerfAttempt({
            routeUrl,
            route,
            multiRoute,
            device,
            chromePath,
            coldGpu,
            cpuSlowdown,
            outDir,
            writeReports,
            projectRoot,
            waivers,
            timeoutMs,
            locale,
            signal,
            lhWarmup,
            launchFn,
            lighthouseRunner: options.lighthouseRunner,
            perfAdapter: options.perfAdapter,
          }),
        onRetry: ({ attempt, maxAttempts, triggeredRules }) => {
          onProgress?.({
            phase: 'perf',
            detail: rimT(
              locale,
              `噪声指标边缘未达标 (${triggeredRules.join(', ')}), 串行重跑 ${device} (${attempt}/${maxAttempts})`,
              `Borderline perf failure (${triggeredRules.join(', ')}), retrying ${device} sequentially (${attempt}/${maxAttempts})`,
            ),
          });
        },
      });
      summaries.push(summary);
    }
  }

  const finalFindings = buildPerfFindings(
    summaries,
    thresholds,
    waivers,
    locale,
    deviceThresholds,
  );
  const probeStatus = aggregateProbeStatus(finalFindings, 'PASS');
  const stabilizationRecords = summaries
    .filter((s) => s.stabilization?.retried === true)
    .map((s) => ({
      device: s.preset,
      route: s.route ?? '/',
      ...s.stabilization!,
    }));
  const diagnostics = summaries.map((s) => ({
    device: s.preset,
    route: s.route ?? '/',
    ...(s.lcpElement !== undefined ? { lcpElement: s.lcpElement } : {}),
    opportunities: s.opportunities ?? [],
    deprecations: s.deprecations ?? [],
    consoleErrors: s.consoleErrors ?? [],
  }));

  return {
    probe: {
      id: 'perf',
      status: probeStatus,
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      metrics: buildPerfMetrics(summaries),
      findings: finalFindings,
      evidence: {
        adapter: options.perfAdapter?.name ?? 'lighthouse',
        ...(siteProfile !== undefined ? { siteProfile } : {}),
        ...(deviceThresholds !== undefined ? { deviceThresholds } : {}),
        coldGpu,
        cpuSlowdown,
        noiseRetries,
        routes: effectiveRoutes,
        devices,
        diagnostics,
        ...(stabilizationRecords.length > 0
          ? { stabilization: stabilizationRecords }
          : {}),
      },
    },
    status: toLegacyStatus(probeStatus),
    summaries,
  };
}

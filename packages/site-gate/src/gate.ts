/**
 * `@iyowei/site-gate` 主编排引擎 (`runSiteGate` + 只读体检 `diagnoseSiteGate`)。
 * 并发优化: 在首个无头 Chrome 冷启动窗口并发运行 HTTP/安全头探针, 让 HTTP 门禁净增耗时趋近 0ms。
 */
import { dirname, resolve } from 'node:path';

import { startTargetBridge } from './bridge.ts';
import { launchChrome, resolveChromePath } from './chrome.ts';
import { DEFAULT_THRESHOLDS, loadSiteGateConfig } from './config.ts';
import { SiteGateError } from './errors.ts';
import { runHttpGate } from './http-gate.ts';
import { runLighthousePresetAudit } from './lighthouse-gate.ts';
import { type SiteGateLocale, pickLocale, sgT } from './locale.ts';
import { getRuntimeInfo } from './runtime.ts';
import { runSmokeGate } from './smoke-gate.ts';
import type {
  BridgeConfig,
  GateKind,
  HttpGateResult,
  LighthousePreset,
  LighthousePresetSummary,
  LighthouseThresholds,
  RunSiteGateOptions,
  SiteGateConfig,
  SiteGateDeps,
  SiteGateReport,
  SmokeGateResult,
} from './types.ts';
import { evaluateGateVerdict } from './verdict.ts';

function resolveEnabledGates(
  config: SiteGateConfig,
  only?: readonly GateKind[],
  skip?: readonly GateKind[],
): ReadonlySet<GateKind> {
  const base = new Set<GateKind>(['http', 'lighthouse', 'smoke']);
  if (config.http?.enabled === false) base.delete('http');
  if (config.smoke?.enabled === false) base.delete('smoke');

  if (only !== undefined && only.length > 0) {
    const next = new Set<GateKind>();
    for (const gate of only) next.add(gate);
    for (const skipped of skip ?? []) next.delete(skipped);
    return next;
  }
  for (const skipped of skip ?? []) base.delete(skipped);
  return base;
}

function mergeThresholds(
  config: SiteGateConfig,
  options: RunSiteGateOptions,
): LighthouseThresholds {
  const c = config.thresholds;
  return {
    performance:
      options.minPerf ?? c?.performance ?? DEFAULT_THRESHOLDS.performance,
    accessibility:
      options.minA11y ?? c?.accessibility ?? DEFAULT_THRESHOLDS.accessibility,
    bestPractices:
      options.minBp ?? c?.bestPractices ?? DEFAULT_THRESHOLDS.bestPractices,
    seo: options.minSeo ?? c?.seo ?? DEFAULT_THRESHOLDS.seo,
    maxLongTasks:
      options.maxLongTasks ??
      c?.maxLongTasks ??
      DEFAULT_THRESHOLDS.maxLongTasks,
    ...(options.maxTbtMs !== undefined || c?.maxTbtMs !== undefined
      ? { maxTbtMs: options.maxTbtMs ?? c?.maxTbtMs }
      : {}),
    ...(options.maxCls !== undefined || c?.maxCls !== undefined
      ? { maxCls: options.maxCls ?? c?.maxCls }
      : {}),
  };
}

function resolveBridgeOverride(
  config: SiteGateConfig,
  options: RunSiteGateOptions,
): BridgeConfig | undefined {
  if (
    options.bridgeModule !== undefined &&
    options.bridgeModule.trim() !== ''
  ) {
    return {
      type: 'module',
      entry: options.bridgeModule.trim(),
    };
  }
  if (
    options.startCommand !== undefined &&
    options.startCommand.trim() !== ''
  ) {
    return {
      type: 'command',
      command: options.startCommand.trim(),
    };
  }
  if (options.serveDir !== undefined && options.serveDir.trim() !== '') {
    return {
      type: 'static',
      dir: options.serveDir.trim(),
    };
  }
  return config.bridge;
}

function checkAborted(
  signal: AbortSignal | undefined,
  locale: SiteGateLocale,
): void {
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '门禁执行已取消', 'Site gate execution cancelled'),
    );
  }
}

async function executeEnabledGates(input: {
  readonly targetUrl: string;
  readonly projectRoot: string;
  readonly config: SiteGateConfig;
  readonly enabledGates: ReadonlySet<GateKind>;
  readonly presets: readonly LighthousePreset[];
  readonly cpuSlowdown: number | null;
  readonly coldGpu: boolean;
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly chromePath: string;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly onProgress?: RunSiteGateOptions['onProgress'];
  readonly deps: SiteGateDeps;
}): Promise<{
  httpResult: HttpGateResult;
  lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled';
  lhReason?: string;
  lhSummaries: LighthousePresetSummary[];
  smokeResult: SmokeGateResult;
}> {
  const {
    targetUrl,
    projectRoot,
    config,
    enabledGates,
    presets,
    cpuSlowdown,
    coldGpu,
    outDir,
    writeReports,
    chromePath,
    timeoutMs,
    locale,
    signal,
    onProgress,
    deps,
  } = input;
  const launchFn = deps.launchChromeFn ?? launchChrome;
  const smokeRunner = deps.runSmokeFn ?? runSmokeGate;

  let httpResult: HttpGateResult = {
    status: 'disabled',
    routes: [],
    elapsedMs: 0,
  };
  let lhStatus: 'pass' | 'warn' | 'fail' | 'skip' | 'disabled' = 'disabled';
  let lhReason: string | undefined;
  const lhSummaries: LighthousePresetSummary[] = [];
  let smokeResult: SmokeGateResult = {
    status: 'disabled',
    mode: 'disabled',
    pageExceptions: [],
    consoleErrors: [],
    failedRequests: [],
    steps: [],
    elapsedMs: 0,
  };

  checkAborted(signal, locale);
  const httpPromise = enabledGates.has('http')
    ? (() => {
        onProgress?.({
          phase: 'http',
          detail: sgT(
            locale,
            `探测 HTTP ${targetUrl}`,
            `Probing HTTP ${targetUrl}`,
          ),
        });
        return runHttpGate({
          targetUrl,
          config: config.http ?? {},
          timeoutMs: Math.min(timeoutMs, 20_000),
          locale,
          signal,
          fetchFn: deps.fetchFn,
        });
      })()
    : null;

  if (enabledGates.has('lighthouse')) {
    lhStatus = 'pass';
    for (const preset of presets) {
      checkAborted(signal, locale);
      onProgress?.({
        phase: 'lighthouse',
        detail: sgT(
          locale,
          `运行 Lighthouse (${preset})`,
          `Running Lighthouse (${preset})`,
        ),
      });
      const session = await launchFn({
        chromePath,
        coldGpu,
        timeoutMs: Math.min(timeoutMs, 25_000),
        locale,
        signal,
      });
      try {
        const summary = await runLighthousePresetAudit({
          url: targetUrl,
          port: session.port,
          preset,
          cpuSlowdown,
          outDir,
          writeReports,
          cwd: projectRoot,
          locale,
          signal,
          runner: deps.lighthouseRunner,
        });
        lhSummaries.push(summary);
      } finally {
        await session.cleanup();
      }
    }
    if (lhSummaries.length === 0) {
      lhStatus = 'skip';
      lhReason = sgT(
        locale,
        '未配置任何 Lighthouse 档位',
        'No Lighthouse presets configured',
      );
    }
  }

  if (httpPromise !== null) httpResult = await httpPromise;

  if (enabledGates.has('smoke')) {
    checkAborted(signal, locale);
    onProgress?.({
      phase: 'smoke',
      detail: sgT(
        locale,
        '运行 CDP 运行时冒烟检查',
        'Running CDP runtime smoke checks',
      ),
    });
    smokeResult = await smokeRunner({
      targetUrl,
      chromePath,
      config: config.smoke ?? {},
      cwd: projectRoot,
      timeoutMs,
      locale,
      signal,
    });
  }

  return { httpResult, lhStatus, lhReason, lhSummaries, smokeResult };
}

/** 端到端运行站点质量门禁 (HTTP + Lighthouse + CDP 冒烟) 并返回完整结构化报告 */
export async function runSiteGate(
  options: RunSiteGateOptions = {},
  deps: SiteGateDeps = {},
): Promise<SiteGateReport> {
  const startedAt = performance.now();
  const locale = pickLocale(options.locale);
  const cwd = resolve(options.cwd ?? process.cwd());
  checkAborted(options.signal, locale);

  const loaded = loadSiteGateConfig({
    cwd,
    configPath: options.configPath,
    locale,
  });
  const config = loaded.config;
  const projectRoot = loaded.path !== null ? dirname(loaded.path) : cwd;

  const enabledGates = resolveEnabledGates(config, options.only, options.skip);
  const strict = options.strict ?? config.strict ?? false;
  const thresholds = mergeThresholds(config, options);
  const presets: readonly LighthousePreset[] = options.presets ??
    config.presets ?? ['mobile', 'desktop'];
  const cpuSlowdown = options.cpuSlowdown ?? config.cpuSlowdown ?? null;
  const coldGpu = options.coldGpu ?? config.coldGpu ?? false;
  const outDir = options.outDir ?? config.outDir ?? 'dist/lighthouse';
  const writeReports = options.writeReports ?? config.writeReports ?? true;
  const timeoutMs = options.timeoutMs ?? config.timeoutMs ?? 60_000;
  const strictAllowSkip = options.strictAllowSkip ?? config.strictAllowSkip;

  const needsChrome =
    enabledGates.has('lighthouse') ||
    (enabledGates.has('smoke') && (config.smoke?.argv?.length ?? 0) === 0);

  let chromePath = '';
  if (needsChrome) {
    const found =
      deps.resolveChrome !== undefined
        ? deps.resolveChrome(options.chromePath)
        : resolveChromePath({ explicitPath: options.chromePath });
    if (found.path === null) {
      throw new SiteGateError(
        'CHROME_NOT_FOUND',
        sgT(
          locale,
          '未检测到本机 Chrome / Chromium / Edge, 请安装浏览器或通过 --chrome-path / CHROME_PATH 指定绝对路径',
          'No local Chrome / Chromium / Edge binary detected; install a browser or pass --chrome-path / CHROME_PATH',
        ),
      );
    }
    chromePath = found.path;
  }

  options.onProgress?.({
    phase: 'bridge',
    detail: sgT(locale, '准备目标站点桥接', 'Preparing target site bridge'),
  });
  const target = await startTargetBridge({
    projectRoot,
    url: options.url ?? config.url,
    path: options.path ?? config.path,
    bridge: resolveBridgeOverride(config, options),
    locale,
    signal: options.signal,
    fetchFn: deps.fetchFn,
  });

  let executed: Awaited<ReturnType<typeof executeEnabledGates>>;
  try {
    executed = await executeEnabledGates({
      targetUrl: target.url,
      projectRoot,
      config,
      enabledGates,
      presets,
      cpuSlowdown,
      coldGpu,
      outDir,
      writeReports,
      chromePath,
      timeoutMs,
      locale,
      signal: options.signal,
      onProgress: options.onProgress,
      deps,
    });
  } finally {
    await target.stop().catch(() => {});
  }

  let { lhStatus } = executed;
  const verdict = evaluateGateVerdict({
    strict,
    strictAllowSkip,
    thresholds,
    http: executed.httpResult,
    lighthouseStatus: lhStatus,
    lighthouseReason: executed.lhReason,
    lighthouseSummaries: executed.lhSummaries,
    smoke: executed.smokeResult,
    locale,
  });

  if (enabledGates.has('lighthouse') && lhStatus === 'pass') {
    const lhFailed = verdict.failures.some(
      (item) => item.gate === 'lighthouse',
    );
    const lhSkipped = verdict.skipped.some(
      (item) => item.gate === 'lighthouse',
    );
    if (lhFailed) lhStatus = 'fail';
    else if (lhSkipped) lhStatus = 'skip';
  }

  options.onProgress?.({
    phase: 'done',
    detail: sgT(locale, '门禁检查完成', 'Site gate checks completed'),
  });

  return {
    targetUrl: target.url,
    bridge: { mode: target.mode, detail: target.detail },
    configPath: loaded.path,
    runtime: getRuntimeInfo(),
    strict,
    passed: verdict.passed,
    thresholds,
    http: executed.httpResult,
    lighthouse: {
      status: lhStatus,
      summaries: executed.lhSummaries,
      ...(executed.lhReason !== undefined ? { reason: executed.lhReason } : {}),
    },
    smoke: executed.smokeResult,
    verdict,
    elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
  };
}

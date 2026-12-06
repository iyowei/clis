/**
 * `@iyowei/rim` 五大统一探针主编排引擎 (`runRim`)。
 * - 解析配置、探针集合、预算阈值与桥接目标;
 * - 全程挂载 `LifecycleGuard` LIFO 清理栈, 退出与中止时必清理本地桥接与浏览器进程;
 * - 委托 `gate-pipeline.ts` 并发推进探针并完成基线/HTML 报告收口。
 */
import { dirname, resolve } from 'node:path';

import { startTargetBridge } from './bridge.ts';
import { resolveChromePath } from './chrome.ts';
import { DEFAULT_THRESHOLDS, loadRimConfig } from './config.ts';
import { RimError } from './errors.ts';
import {
  checkAborted,
  executeProbePipeline,
  finalizeBaselineAndHtml,
} from './gate-pipeline.ts';
import { pickLocale, rimT } from './locale.ts';
import { getRuntimeInfo } from './runtime.ts';
import { LifecycleGuard } from './security.ts';
import type {
  AuditPreset,
  BridgeConfig,
  DeviceMode,
  GateKind,
  LighthouseThresholds,
  ProbeId,
  RimConfig,
  RimDeps,
  RimReport,
  RunRimOptions,
} from './types.ts';
import { evaluateGateVerdict } from './verdict.ts';

const ALL_PROBES: readonly ProbeId[] = [
  'proto',
  'sec',
  'perf',
  'quality',
  'load',
];

function expandGateKind(kind: GateKind): readonly ProbeId[] {
  if (kind === 'http') return ['proto', 'sec'];
  if (kind === 'lighthouse') return ['perf'];
  if (kind === 'smoke') return ['quality'];
  return [kind];
}

function resolveEnabledProbes(
  preset: AuditPreset,
  config: RimConfig,
  only?: readonly GateKind[],
  skip?: readonly GateKind[],
): { enabled: ReadonlySet<ProbeId>; disabled: readonly ProbeId[] } {
  const active = new Set<ProbeId>();
  if (preset === 'quick') {
    active.add('proto');
    active.add('sec');
  } else if (preset === 'ci') {
    active.add('proto');
    active.add('sec');
    active.add('perf');
    const smokeConfigured =
      config.quality?.enabled === true ||
      config.smoke?.enabled === true ||
      config.quality?.smoke?.enabled === true ||
      (config.smoke?.steps?.length ?? 0) > 0 ||
      (config.quality?.smoke?.steps?.length ?? 0) > 0 ||
      (config.smoke?.argv?.length ?? 0) > 0 ||
      (config.quality?.smoke?.argv?.length ?? 0) > 0;
    if (smokeConfigured) active.add('quality');
  } else {
    for (const p of ALL_PROBES) active.add(p);
  }

  if (config.proto?.enabled === false || config.http?.enabled === false) {
    active.delete('proto');
  }
  if (config.sec?.enabled === false) active.delete('sec');
  if (config.quality?.enabled === false) {
    active.delete('quality');
  } else if (
    config.smoke?.enabled === false &&
    preset === 'ci' &&
    config.quality?.enabled !== true
  ) {
    active.delete('quality');
  }
  if (config.load?.enabled === false) active.delete('load');

  if (only !== undefined && only.length > 0) {
    active.clear();
    for (const k of only) {
      for (const p of expandGateKind(k)) active.add(p);
    }
  }
  for (const k of skip ?? []) {
    for (const p of expandGateKind(k)) active.delete(p);
  }

  const disabled = ALL_PROBES.filter((p) => !active.has(p));
  return { enabled: active, disabled };
}

function mergeThresholds(
  config: RimConfig,
  options: RunRimOptions,
): LighthouseThresholds {
  const b = config.budgets?.lighthouse;
  const c = config.thresholds;
  return {
    performance:
      options.minPerf ??
      b?.minPerf ??
      b?.performance ??
      c?.performance ??
      DEFAULT_THRESHOLDS.performance,
    accessibility:
      options.minA11y ??
      b?.minA11y ??
      b?.accessibility ??
      c?.accessibility ??
      DEFAULT_THRESHOLDS.accessibility,
    bestPractices:
      options.minBp ??
      b?.minBp ??
      b?.bestPractices ??
      c?.bestPractices ??
      DEFAULT_THRESHOLDS.bestPractices,
    seo:
      options.minSeo ?? b?.minSeo ?? b?.seo ?? c?.seo ?? DEFAULT_THRESHOLDS.seo,
    maxLongTasks:
      options.maxLongTasks ??
      b?.maxLongTasks ??
      c?.maxLongTasks ??
      DEFAULT_THRESHOLDS.maxLongTasks,
    ...(options.maxTbtMs !== undefined ||
    b?.maxTbtMs !== undefined ||
    c?.maxTbtMs !== undefined
      ? { maxTbtMs: options.maxTbtMs ?? b?.maxTbtMs ?? c?.maxTbtMs }
      : {}),
    ...(options.maxCls !== undefined ||
    b?.maxCls !== undefined ||
    c?.maxCls !== undefined
      ? { maxCls: options.maxCls ?? b?.maxCls ?? c?.maxCls }
      : {}),
  };
}

function resolveBridgeOverride(
  config: RimConfig,
  options: RunRimOptions,
  cwd: string,
): BridgeConfig | undefined {
  if (
    options.bridgeModule !== undefined &&
    options.bridgeModule.trim() !== ''
  ) {
    return {
      type: 'module',
      entry: resolve(cwd, options.bridgeModule.trim()),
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
      dir: resolve(cwd, options.serveDir.trim()),
    };
  }
  return config.bridge;
}

function pickRawRoutes(
  config: RimConfig,
  options: RunRimOptions,
): readonly string[] {
  if (options.paths !== undefined && options.paths.length > 0) {
    return options.paths;
  }
  if (options.path !== undefined && options.path.trim() !== '') {
    return [options.path];
  }
  if (config.routes !== undefined && config.routes.length > 0) {
    return config.routes;
  }
  if (config.path !== undefined && config.path.trim() !== '') {
    return [config.path];
  }
  return ['/'];
}

function normalizeRoutePath(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed === '' || trimmed === '/') return '/';
  if (trimmed.startsWith('/')) return trimmed;
  return `/${trimmed}`;
}

function resolveRoutesList(
  config: RimConfig,
  options: RunRimOptions,
): string[] {
  const raw = pickRawRoutes(config, options);
  const out: string[] = [];
  const seen = new Set<string>();
  for (const r of raw) {
    const norm = normalizeRoutePath(r);
    if (!seen.has(norm)) {
      seen.add(norm);
      out.push(norm);
    }
  }
  return out;
}

function resolveTargetInputs(
  config: RimConfig,
  options: RunRimOptions,
  routes: readonly string[],
): {
  hasCliBridgeOverride: boolean;
  effectiveUrl: string | undefined;
  initialPath: string | undefined;
} {
  const hasCliBridgeOverride =
    (options.bridgeModule !== undefined &&
      options.bridgeModule.trim() !== '') ||
    (options.startCommand !== undefined &&
      options.startCommand.trim() !== '') ||
    (options.serveDir !== undefined && options.serveDir.trim() !== '');
  const hasLocalConfig =
    options.local === true ||
    hasCliBridgeOverride ||
    config.bridge !== undefined ||
    config.local !== undefined;

  let effectiveUrl: string | undefined;
  if (options.url !== undefined && options.url.trim() !== '') {
    effectiveUrl = options.url;
  } else if (!hasLocalConfig) {
    effectiveUrl = config.url ?? config.baseUrl;
  }

  let initialPath: string | undefined;
  if (options.paths !== undefined && options.paths.length > 0) {
    initialPath = routes[0];
  } else if (options.path !== undefined) {
    initialPath = options.path;
  } else if (effectiveUrl === undefined) {
    initialPath = routes[0];
  }

  return { hasCliBridgeOverride, effectiveUrl, initialPath };
}

/** 端到端运行五大统一站点质量探针并返回完整结构化报告 */
export async function runRim(
  options: RunRimOptions = {},
  deps: RimDeps = {},
): Promise<RimReport> {
  const startedAt = performance.now();
  const locale = pickLocale(options.locale);
  const cwd = resolve(options.cwd ?? process.cwd());
  checkAborted(options.signal, locale);

  const loaded = loadRimConfig({
    cwd,
    configPath: options.configPath,
    locale,
  });
  const config = loaded.config;
  const projectRoot = loaded.path !== null ? dirname(loaded.path) : cwd;

  const preset: AuditPreset = options.preset ?? config.preset ?? 'ci';
  const { enabled, disabled } = resolveEnabledProbes(
    preset,
    config,
    options.only,
    options.skip,
  );
  const strict = options.strict ?? config.strict ?? false;
  const thresholds = mergeThresholds(config, options);
  const devices: readonly DeviceMode[] = options.devices ??
    options.presets ??
    config.devices ??
    config.presets ?? ['mobile', 'desktop'];
  const routes = resolveRoutesList(config, options);
  const cpuSlowdown = options.cpuSlowdown ?? config.cpuSlowdown ?? null;
  const coldGpu = options.coldGpu ?? config.coldGpu ?? false;
  const outDir =
    options.outDir !== undefined
      ? resolve(cwd, options.outDir)
      : (config.outDir ?? 'dist/lighthouse');
  const writeReports = options.writeReports ?? config.writeReports ?? true;
  const timeoutMs = options.timeoutMs ?? config.timeoutMs ?? 60_000;
  const strictAllowSkip = options.strictAllowSkip ?? config.strictAllowSkip;

  const hasExplicitSmokeCommand =
    (config.quality?.smoke?.argv?.length ?? config.smoke?.argv?.length ?? 0) >
    0;
  const chromeRequired = enabled.has('perf');
  const chromeUseful =
    chromeRequired ||
    (enabled.has('quality') && !hasExplicitSmokeCommand) ||
    (enabled.has('proto') && preset !== 'quick');

  let chromePath: string | null = null;
  if (chromeUseful) {
    const found =
      deps.resolveChrome !== undefined
        ? deps.resolveChrome(options.chromePath)
        : resolveChromePath({ explicitPath: options.chromePath });
    chromePath = found.path;
    if (chromeRequired && chromePath === null) {
      throw new RimError(
        'CHROME_NOT_FOUND',
        rimT(
          locale,
          '未检测到本机 Chrome / Chromium / Edge, 请安装浏览器或通过 --chrome-path / RIM_CHROME_PATH / CHROME_PATH 指定绝对路径',
          'No local Chrome / Chromium / Edge binary detected; install a browser or pass --chrome-path / RIM_CHROME_PATH / CHROME_PATH',
        ),
      );
    }
  }

  options.onProgress?.({
    phase: 'bridge',
    detail: rimT(locale, '准备目标站点桥接', 'Preparing target site bridge'),
  });
  const { hasCliBridgeOverride, effectiveUrl, initialPath } =
    resolveTargetInputs(config, options, routes);

  const guard = new LifecycleGuard();
  guard.assertNotShuttingDown(locale);
  const target = await startTargetBridge({
    projectRoot: hasCliBridgeOverride ? cwd : projectRoot,
    url: effectiveUrl,
    localOnly: options.local === true,
    path: initialPath,
    bridge: resolveBridgeOverride(config, options, cwd),
    local: config.local,
    locale,
    signal: options.signal,
    fetchFn: deps.fetchFn,
  });
  guard.register(() => target.stop());

  let pipelineOut;
  try {
    pipelineOut = await executeProbePipeline({
      target,
      preset,
      enabled,
      routes,
      devices,
      projectRoot,
      chromePath,
      coldGpu,
      cpuSlowdown,
      outDir,
      writeReports,
      thresholds,
      timeoutMs,
      locale,
      config,
      options,
      deps,
    });
  } finally {
    await guard.cleanupAll();
  }

  const orderMap = new Map<ProbeId, number>(
    ALL_PROBES.map((id, idx) => [id, idx]),
  );
  pipelineOut.probeResults.sort(
    (a, b) => (orderMap.get(a.id) ?? 99) - (orderMap.get(b.id) ?? 99),
  );

  const verdict = evaluateGateVerdict({
    strict,
    strictAllowSkip,
    thresholds,
    waivers: config.waivers,
    probes: pipelineOut.probeResults,
    disabledProbes: disabled,
    http: pipelineOut.httpResult,
    lighthouseStatus: pipelineOut.lhStatus,
    lighthouseReason: pipelineOut.lhReason,
    lighthouseSummaries: pipelineOut.lhSummaries,
    smoke: pipelineOut.smokeResult,
    locale,
  });

  let lhStatus = pipelineOut.lhStatus;
  if (enabled.has('perf') && lhStatus === 'pass') {
    const lhFailed = verdict.failures.some(
      (item) => item.gate === 'lighthouse' || item.gate === 'perf',
    );
    const lhSkipped = verdict.skipped.some(
      (item) => item.gate === 'lighthouse' || item.gate === 'perf',
    );
    if (lhFailed) lhStatus = 'fail';
    else if (lhSkipped) lhStatus = 'skip';
  }

  const effectiveReportRoutes =
    options.url !== undefined &&
    options.paths === undefined &&
    options.path === undefined
      ? [new URL(target.url).pathname]
      : routes;

  const baseReport: RimReport = {
    targetUrl: target.url,
    routes: effectiveReportRoutes,
    preset,
    devices,
    bridge: { mode: target.mode, detail: target.detail },
    configPath: loaded.path,
    runtime: getRuntimeInfo(),
    strict,
    passed: verdict.passed,
    thresholds,
    probes: pipelineOut.probeResults,
    disabledProbes: disabled,
    http: pipelineOut.httpResult,
    lighthouse: {
      status: lhStatus,
      summaries: pipelineOut.lhSummaries,
      ...(pipelineOut.lhReason !== undefined
        ? { reason: pipelineOut.lhReason }
        : {}),
    },
    smoke: pipelineOut.smokeResult,
    verdict,
    elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
  };

  const finalReport = await finalizeBaselineAndHtml({
    baseReport,
    targetUrl: target.url,
    bridgeMode: target.mode,
    configName: config.name,
    cwd,
    locale,
    options,
  });

  options.onProgress?.({
    phase: 'done',
    detail: rimT(locale, '门禁检查完成', 'Rim audit checks completed'),
  });

  return finalReport;
}

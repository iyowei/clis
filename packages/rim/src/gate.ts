/**
 * `@iyowei/rim` 五大统一探针主编排引擎 (`runRim`)。
 * - 解析配置、探针集合、预算阈值与桥接目标;
 * - 全程挂载 `LifecycleGuard` LIFO 清理栈, 退出与中止时必清理本地桥接与浏览器进程;
 * - 委托 `gate-pipeline.ts` 并发推进探针并完成靶向过滤、AI 反馈标注、基线与 HTML 报告收口。
 */
import { dirname, resolve } from 'node:path';

import { startTargetBridge } from './bridge.ts';
import { loadRimConfig } from './config.ts';
import {
  annotateLighthouseSummariesWithOwner,
  annotateProbeResultsWithFeedback,
  annotateVerdictWithFeedback,
} from './feedback.ts';
import {
  ALL_PROBES,
  mergeDeviceThresholds,
  mergeThresholds,
  resolveBridgeOverride,
  resolveEnabledProbes,
  resolveRequiredChromePath,
  resolveRoutesList,
  resolveSiteProfile,
  resolveTargetInputs,
} from './gate-options.ts';
import {
  checkAborted,
  executeProbePipeline,
  finalizeBaselineAndHtml,
} from './gate-pipeline.ts';
import { pickLocale, rimT } from './locale.ts';
import { DEFAULT_NOISE_RETRIES } from './perf-stabilize.ts';
import { filterProbeResultsByRules } from './rules-filter.ts';
import { normalizeRuleFilters, planRuleExecution } from './rules.ts';
import { getRuntimeInfo } from './runtime.ts';
import { LifecycleGuard } from './security.ts';
import type {
  AuditPreset,
  DeviceMode,
  ProbeId,
  RimDeps,
  RimReport,
  RunRimOptions,
  SiteProfile,
} from './types.ts';
import { evaluateGateVerdict } from './verdict.ts';

function buildRimBaseReport(input: {
  readonly target: {
    readonly url: string;
    readonly mode: RimReport['bridge']['mode'];
    readonly detail: string;
    readonly isLocal: boolean;
  };
  readonly routes: readonly string[];
  readonly preset: AuditPreset;
  readonly siteProfile: SiteProfile;
  readonly devices: readonly DeviceMode[];
  readonly activeRules: readonly string[];
  readonly enabled: ReadonlySet<ProbeId>;
  readonly disabled: readonly ProbeId[];
  readonly configPath: string | null;
  readonly config: Parameters<typeof mergeThresholds>[0];
  readonly strict: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly thresholds: ReturnType<typeof mergeThresholds>;
  readonly deviceThresholds: ReturnType<typeof mergeDeviceThresholds>;
  readonly pipelineOut: Awaited<ReturnType<typeof executeProbePipeline>>;
  readonly options: RunRimOptions;
  readonly locale: ReturnType<typeof pickLocale>;
  readonly startedAt: number;
}): RimReport {
  const {
    target,
    routes,
    preset,
    siteProfile,
    devices,
    activeRules,
    enabled,
    disabled,
    configPath,
    config,
    strict,
    strictAllowSkip,
    thresholds,
    deviceThresholds,
    pipelineOut,
    options,
    locale,
    startedAt,
  } = input;

  const orderMap = new Map<ProbeId, number>(
    ALL_PROBES.map((id, idx) => [id, idx]),
  );
  pipelineOut.probeResults.sort(
    (a, b) => (orderMap.get(a.id) ?? 99) - (orderMap.get(b.id) ?? 99),
  );

  const scopedProbes =
    activeRules.length > 0
      ? filterProbeResultsByRules({
          probes: pipelineOut.probeResults,
          lhSummaries: pipelineOut.lhSummaries,
          rules: activeRules,
          targetUrl: target.url,
          config,
          thresholds,
          deviceThresholds,
          locale,
        })
      : pipelineOut.probeResults;

  const feedbackCtx = {
    targetUrl: target.url,
    bridgeMode: target.mode,
    isLocal: target.isLocal,
    strict,
    siteProfile: options.siteProfile,
    allowLoad: options.allowLoad,
    configPath: options.configPath,
    multiRoute: routes.length > 1,
    serveDir: options.serveDir,
    bridgeModule: options.bridgeModule,
    startCommand: options.startCommand,
  };
  const annotatedProbes = annotateProbeResultsWithFeedback(
    scopedProbes,
    feedbackCtx,
  );
  const annotatedLhSummaries = annotateLighthouseSummariesWithOwner(
    pipelineOut.lhSummaries,
    target.isLocal,
  );

  const rawVerdict = evaluateGateVerdict({
    strict,
    strictAllowSkip,
    ...(activeRules.length > 0 ? { rules: activeRules } : {}),
    thresholds,
    deviceThresholds,
    waivers: config.waivers,
    probes: annotatedProbes,
    disabledProbes: disabled,
    http: pipelineOut.httpResult,
    lighthouseStatus: pipelineOut.lhStatus,
    lighthouseReason: pipelineOut.lhReason,
    lighthouseSummaries: annotatedLhSummaries,
    smoke: pipelineOut.smokeResult,
    locale,
  });
  const verdict = annotateVerdictWithFeedback(rawVerdict, feedbackCtx);

  let lhStatus = pipelineOut.lhStatus;
  if (enabled.has('perf') && lhStatus === 'pass') {
    if (
      verdict.failures.some(
        (item) => item.gate === 'lighthouse' || item.gate === 'perf',
      )
    ) {
      lhStatus = 'fail';
    } else if (
      verdict.skipped.some(
        (item) => item.gate === 'lighthouse' || item.gate === 'perf',
      )
    ) {
      lhStatus = 'skip';
    }
  }

  const effectiveReportRoutes =
    options.url !== undefined &&
    options.paths === undefined &&
    options.path === undefined
      ? [new URL(target.url).pathname]
      : routes;

  return {
    targetUrl: target.url,
    routes: effectiveReportRoutes,
    preset,
    siteProfile,
    devices,
    ...(activeRules.length > 0 ? { rules: activeRules } : {}),
    bridge: { mode: target.mode, detail: target.detail },
    configPath,
    runtime: { ...getRuntimeInfo(), profile: siteProfile },
    strict,
    passed: verdict.passed,
    thresholds,
    deviceThresholds,
    probes: annotatedProbes,
    disabledProbes: disabled,
    http: pipelineOut.httpResult,
    lighthouse: {
      status: lhStatus,
      summaries: annotatedLhSummaries,
      ...(pipelineOut.lhReason !== undefined
        ? { reason: pipelineOut.lhReason }
        : {}),
    },
    smoke: pipelineOut.smokeResult,
    verdict,
    elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
  };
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

  const loaded = loadRimConfig({ cwd, configPath: options.configPath, locale });
  const config = loaded.config;
  const projectRoot = loaded.path !== null ? dirname(loaded.path) : cwd;

  const preset: AuditPreset = options.preset ?? config.preset ?? 'ci';
  const activeRules = normalizeRuleFilters(options.rules, locale);
  const defaultDevices: readonly DeviceMode[] = options.devices ??
    options.presets ??
    config.devices ??
    config.presets ?? ['mobile', 'desktop'];
  const rulePlan =
    activeRules.length > 0
      ? planRuleExecution({
          rules: activeRules,
          explicitOnly: options.only,
          explicitSkip: options.skip,
          explicitDevices: options.devices ?? options.presets,
          defaultDevices,
          preset,
          config,
        })
      : null;
  const { enabled, disabled } =
    rulePlan !== null
      ? { enabled: rulePlan.enabled, disabled: rulePlan.disabled }
      : resolveEnabledProbes(preset, config, options.only, options.skip);
  const strict = options.strict ?? config.strict ?? false;
  const siteProfile = resolveSiteProfile(config, options);
  const thresholds = mergeThresholds(config, options, siteProfile);
  const deviceThresholds = mergeDeviceThresholds(config, options, siteProfile);
  const devices = rulePlan !== null ? rulePlan.devices : defaultDevices;
  const routes = resolveRoutesList(config, options);
  const cpuSlowdown = options.cpuSlowdown ?? config.cpuSlowdown ?? null;
  const coldGpu = options.coldGpu ?? config.coldGpu ?? false;
  const noiseRetries =
    options.noiseRetries ??
    config.perf?.noiseRetries ??
    config.noiseRetries ??
    DEFAULT_NOISE_RETRIES;
  const outDir =
    options.outDir !== undefined
      ? resolve(cwd, options.outDir)
      : (config.outDir ?? 'dist/lighthouse');
  const writeReports = options.writeReports ?? config.writeReports ?? true;
  const timeoutMs = options.timeoutMs ?? config.timeoutMs ?? 60_000;
  const strictAllowSkip = options.strictAllowSkip ?? config.strictAllowSkip;

  const chromePath = resolveRequiredChromePath({
    enabled,
    preset,
    config,
    rulePlan,
    options,
    deps,
    locale,
  });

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
      noiseRetries,
      ...(activeRules.length > 0 ? { activeRules } : {}),
      ...(rulePlan !== null ? { substages: rulePlan.substages } : {}),
      outDir,
      writeReports,
      thresholds,
      deviceThresholds,
      siteProfile,
      timeoutMs,
      locale,
      config,
      options,
      deps,
    });
  } finally {
    await guard.cleanupAll();
  }

  const baseReport = buildRimBaseReport({
    target,
    routes,
    preset,
    siteProfile,
    devices,
    activeRules,
    enabled,
    disabled,
    configPath: loaded.path,
    config,
    strict,
    strictAllowSkip,
    thresholds,
    deviceThresholds,
    pipelineOut,
    options,
    locale,
    startedAt,
  });

  const finalReport = await finalizeBaselineAndHtml({
    baseReport,
    targetUrl: target.url,
    bridgeMode: target.mode,
    configName: config.name,
    cwd,
    projectRoot,
    locale,
    options,
  });

  options.onProgress?.({
    phase: 'done',
    detail: rimT(locale, '门禁检查完成', 'Rim audit checks completed'),
  });

  return finalReport;
}

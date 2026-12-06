/**
 * `runRim` 探针规划、阈值合并、路由规整与桥接输入解析子模块 (`gate-options.ts`)。
 */
import { resolve } from 'node:path';

import { resolveChromePath } from './chrome.ts';
import { DEFAULT_THRESHOLDS } from './config.ts';
import { RimError } from './errors.ts';
import { type RimLocale, rimT } from './locale.ts';
import type { ProtoProbeOutput } from './probe-proto.ts';
import { type RuleExecutionPlan } from './rules.ts';
import type {
  AuditPreset,
  BridgeConfig,
  GateKind,
  HttpGateResult,
  LighthouseThresholds,
  ProbeId,
  RimConfig,
  RimDeps,
  RunRimOptions,
} from './types.ts';

export const ALL_PROBES: readonly ProbeId[] = [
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

export function resolveEnabledProbes(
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
  if (config.perf?.enabled === false) active.delete('perf');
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

export function mergeThresholds(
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

export function resolveBridgeOverride(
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

export function resolveRoutesList(
  config: RimConfig,
  options: RunRimOptions,
): string[] {
  const raw = pickRawRoutes(config, options);
  const out: string[] = [];
  const seen = new Set<string>();
  for (const r of raw) {
    const trimmed = r.trim();
    let norm = '/';
    if (trimmed !== '' && trimmed !== '/') {
      norm = trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
    }
    if (!seen.has(norm)) {
      seen.add(norm);
      out.push(norm);
    }
  }
  return out;
}

export function resolveTargetInputs(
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

export function resolveRequiredChromePath(input: {
  readonly enabled: ReadonlySet<ProbeId>;
  readonly preset: AuditPreset;
  readonly config: RimConfig;
  readonly rulePlan: RuleExecutionPlan | null;
  readonly options: RunRimOptions;
  readonly deps: RimDeps;
  readonly locale: RimLocale;
}): string | null {
  const { enabled, preset, config, rulePlan, options, deps, locale } = input;
  const hasExplicitSmokeCommand =
    (config.quality?.smoke?.argv?.length ?? config.smoke?.argv?.length ?? 0) >
    0;
  const chromeRequired = enabled.has('perf');
  const qualityNeedsChrome =
    enabled.has('quality') &&
    (rulePlan !== null
      ? (rulePlan.substages.qualityWantSmoke && !hasExplicitSmokeCommand) ||
        rulePlan.substages.qualityWantAxe
      : !hasExplicitSmokeCommand);
  const protoNeedsChrome =
    enabled.has('proto') &&
    (rulePlan !== null ? rulePlan.substages.protoWantH2H3 : preset !== 'quick');
  if (!chromeRequired && !qualityNeedsChrome && !protoNeedsChrome) {
    return null;
  }
  const found =
    deps.resolveChrome !== undefined
      ? deps.resolveChrome(options.chromePath)
      : resolveChromePath({ explicitPath: options.chromePath });
  if (chromeRequired && found.path === null) {
    throw new RimError(
      'CHROME_NOT_FOUND',
      rimT(
        locale,
        '未检测到本机 Chrome / Chromium / Edge, 请安装浏览器或通过 --chrome-path / RIM_CHROME_PATH / CHROME_PATH 指定绝对路径',
        'No local Chrome / Chromium / Edge binary detected; install a browser or pass --chrome-path / RIM_CHROME_PATH / CHROME_PATH',
      ),
    );
  }
  return found.path;
}

export function resolveWantH2H3(
  preset: AuditPreset,
  targetUrl: string,
  config: RimConfig,
  sub: RuleExecutionPlan['substages'] | undefined,
): boolean {
  if (config.proto?.checkH2H3 === false) return false;
  const isHttps = targetUrl.toLowerCase().startsWith('https://');
  if (sub !== undefined) return sub.protoWantH2H3 && isHttps;
  return (preset !== 'quick' && isHttps) || config.proto?.checkH2H3 === true;
}

export function resolveEffectiveProtoConfig(
  config: RimConfig,
  sub: RuleExecutionPlan['substages'] | undefined,
  wantH2H3: boolean,
  deferH2H3: boolean,
): RimConfig['proto'] {
  if (sub !== undefined) {
    return {
      ...config.proto,
      check304: config.proto?.check304 !== false && sub.protoWant304,
      checkPreloads:
        config.proto?.checkPreloads !== false && sub.protoWantPreloads,
      checkH2H3: wantH2H3 && !deferH2H3,
    };
  }
  return deferH2H3 ? { ...config.proto, checkH2H3: false } : config.proto;
}

export function resolveEffectiveQualityConfig(
  config: RimConfig,
  sub: RuleExecutionPlan['substages'] | undefined,
): RimConfig['quality'] {
  if (sub === undefined) return config.quality;
  return {
    ...config.quality,
    checkLinks: config.quality?.checkLinks !== false && sub.qualityWantLinks,
    checkAnchors:
      config.quality?.checkAnchors !== false && sub.qualityWantAnchors,
    checkExternalLinks: sub.qualityWantExternalLinks,
    checkAxe: config.quality?.checkAxe !== false && sub.qualityWantAxe,
    runLychee: sub.qualityWantLychee,
    runAxe: sub.qualityWantAxe && config.quality?.runAxe === true,
  };
}

export function checkAborted(
  signal: AbortSignal | undefined,
  locale: RimLocale,
): void {
  if (signal?.aborted === true) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '门禁执行已取消', 'Rim audit execution cancelled'),
    );
  }
}

export function buildHttpGateResult(
  protoOut: ProtoProbeOutput,
): HttpGateResult {
  const routeFailed = protoOut.routeProbeResults.some((r) => !r.passed);
  const routeWarned = protoOut.routeProbeResults.some(
    (r) => r.missingWarnHeaders.length > 0,
  );
  let status: 'pass' | 'warn' | 'fail' = 'pass';
  if (routeFailed) status = 'fail';
  else if (routeWarned) status = 'warn';
  return {
    status,
    routes: protoOut.routeProbeResults,
    elapsedMs: protoOut.probe.durationMs,
    ...(protoOut.probe.reason !== undefined
      ? { reason: protoOut.probe.reason }
      : {}),
  };
}

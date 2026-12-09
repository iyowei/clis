/**
 * `@iyowei/rig` 核心门禁编排入口 (`runRig`)。
 */
import { existsSync, statSync } from 'node:fs';
import { resolve } from 'node:path';

import {
  appendBaselineEntry,
  computeRigBaselineDiff,
  readBaselineHistory,
  toBaselineEntry,
} from './baseline.ts';
import { loadRigConfig } from './config.ts';
import { discoverRepoArtifacts } from './detect-stacks.ts';
import { RigError } from './errors.ts';
import { readGitCommitFast, scanSourceFiles } from './fs-scan.ts';
import { runComposeProbe } from './probe-compose.ts';
import { runContainerProbe } from './probe-container.ts';
import { runStackProbe } from './probe-stack.ts';
import { runTwelveFactorProbe } from './probe-twelve-factor.ts';
import { ALL_PROBE_IDS, getRuleMeta } from './rules.ts';
import type {
  ProbeResult,
  RigPreset,
  RigProbeId,
  RigReport,
  RigRuntimeTestConfig,
  RunRigOptions,
} from './types.ts';
import { applyWaiversToProbes, buildRigVerdict } from './verdict.ts';

function resolveActiveProbes(input: {
  readonly preset: RigPreset;
  readonly only?: readonly RigProbeId[];
  readonly skip?: readonly RigProbeId[];
  readonly rules?: readonly string[];
}): RigProbeId[] {
  const skipSet = new Set<RigProbeId>(input.skip ?? []);
  let base: RigProbeId[];

  if (input.only !== undefined && input.only.length > 0) {
    base = [...new Set(input.only)];
  } else if (input.preset === 'quick') {
    base = ['container', 'compose'];
  } else {
    base = [...ALL_PROBE_IDS];
  }

  if (input.rules !== undefined && input.rules.length > 0) {
    const ruleProbes = new Set<RigProbeId>();
    for (const ruleId of input.rules) {
      const meta = getRuleMeta(ruleId);
      if (meta) ruleProbes.add(meta.probe);
    }
    base = base.filter((p) => ruleProbes.has(p));
  }

  return base.filter((p) => !skipSet.has(p));
}

function normalizeRules(
  rawRules: readonly string[] | undefined,
  locale: 'zh' | 'en',
): string[] | undefined {
  if (rawRules === undefined || rawRules.length === 0) return undefined;
  const out: string[] = [];
  for (const raw of rawRules) {
    for (const part of raw.split(',')) {
      const id = part.trim();
      if (!id) continue;
      if (getRuleMeta(id) === undefined) {
        throw new RigError(
          'UNKNOWN_RULE',
          locale === 'en' ? `Unknown rule id: ${id}` : `未知规则编号: ${id}`,
        );
      }
      if (!out.includes(id)) out.push(id);
    }
  }
  return out.length > 0 ? out : undefined;
}

export async function runRig(options: RunRigOptions = {}): Promise<RigReport> {
  const now = options.deps?.now ?? (() => Date.now());
  const startedAt = now();
  const locale = options.locale ?? 'zh';
  const isEn = locale === 'en';
  const targetDir = resolve(options.targetDir ?? options.cwd ?? process.cwd());

  if (!existsSync(targetDir) || !statSync(targetDir).isDirectory()) {
    throw new RigError(
      'TARGET_NOT_FOUND',
      isEn
        ? `Target directory not found: ${targetDir}`
        : `目标目录不存在: ${targetDir}`,
    );
  }

  const loaded = loadRigConfig(targetDir, options.configPath, locale);
  const cfg = loaded.config;

  const preset: RigPreset = options.preset ?? cfg.preset ?? 'ci';
  const strict = options.strict ?? cfg.strict ?? false;
  const rules = normalizeRules(options.rules, locale);
  const allowedRules = rules !== undefined ? new Set<string>(rules) : undefined;

  let cfgCompose: string[] = [];
  if (typeof cfg.compose === 'string') {
    cfgCompose = [cfg.compose];
  } else if (Array.isArray(cfg.compose)) {
    cfgCompose = [...cfg.compose];
  }
  let composePaths: readonly string[] | undefined;
  if (options.composePaths && options.composePaths.length > 0) {
    composePaths = options.composePaths;
  } else if (cfgCompose.length > 0) {
    composePaths = cfgCompose;
  }

  const artifacts = discoverRepoArtifacts(targetDir, {
    containerfile: options.containerfile ?? cfg.containerfile,
    composePaths,
    explicitStacks: options.stacks ?? cfg.stacks,
  });

  const activeProbes = resolveActiveProbes({
    preset,
    only: options.only ?? cfg.only,
    skip: options.skip ?? cfg.skip,
    rules,
  });

  const needSourceScan =
    activeProbes.includes('twelve-factor') || activeProbes.includes('stack');
  const sourceFiles = needSourceScan ? scanSourceFiles(targetDir) : [];

  const runtimeEnabled =
    options.runtime ??
    cfg.runtime?.enabled ??
    (preset === 'full' && options.image !== undefined);
  const runtimeCfg: RigRuntimeTestConfig | undefined = runtimeEnabled
    ? {
        ...cfg.runtime,
        enabled: true,
        ...(options.image !== undefined ? { image: options.image } : {}),
      }
    : undefined;

  const rawProbes: ProbeResult[] = [];

  for (const probeId of activeProbes) {
    options.onProgress?.({
      probe: probeId,
      stage: 'start',
      detail: isEn
        ? `Running ${probeId} probe...`
        : `正在执行 ${probeId} 探针...`,
    });

    if (probeId === 'container') {
      rawProbes.push(
        runContainerProbe({
          targetDir,
          containerfilePath: artifacts.containerfilePath,
          ignoreFilePath: artifacts.ignoreFilePath,
          locale,
          allowedRules,
          now,
        }),
      );
    } else if (probeId === 'compose') {
      rawProbes.push(
        runComposeProbe({
          targetDir,
          composeFiles: artifacts.composeFiles,
          serviceFilter: options.service ?? cfg.service,
          locale,
          allowedRules,
          now,
        }),
      );
    } else if (probeId === 'twelve-factor') {
      rawProbes.push(
        await runTwelveFactorProbe({
          targetDir,
          sourceFiles,
          containerfilePath: artifacts.containerfilePath,
          runtimeCfg,
          locale,
          allowedRules,
          deps: options.deps,
          now,
        }),
      );
    } else if (probeId === 'stack') {
      rawProbes.push(
        runStackProbe({
          targetDir,
          detectedStacks: artifacts.detectedStacks,
          sourceFiles,
          containerfilePath: artifacts.containerfilePath,
          locale,
          allowedRules,
          now,
        }),
      );
    }

    options.onProgress?.({
      probe: probeId,
      stage: 'done',
      detail: isEn ? `Completed ${probeId}` : `${probeId} 完成`,
    });
  }

  const allWaivers = [...(cfg.waivers ?? []), ...(options.waivers ?? [])];
  const probes = applyWaiversToProbes(rawProbes, allWaivers);
  const verdict = buildRigVerdict(probes, strict);
  const gitCommit = readGitCommitFast(targetDir);

  let report: RigReport = {
    schemaVersion: 1,
    tool: 'rig',
    timestamp: new Date(now()).toISOString(),
    durationMs: Math.max(0, now() - startedAt),
    targetDir,
    gitCommit,
    preset,
    strict,
    passed: verdict.passed,
    detectedStacks: artifacts.detectedStacks,
    ...(rules !== undefined ? { rules } : {}),
    probes,
    verdict,
  };

  if (options.diffBaseline === true) {
    const history = readBaselineHistory(targetDir, options.baselineCacheDir);
    const previous = history[history.length - 1];
    if (previous !== undefined) {
      report = {
        ...report,
        baselineDiff: computeRigBaselineDiff(previous, toBaselineEntry(report)),
      };
    }
  }

  if (options.saveBaseline === true && rules === undefined) {
    appendBaselineEntry(
      targetDir,
      toBaselineEntry(report),
      options.baselineCacheDir,
    );
  }

  return report;
}

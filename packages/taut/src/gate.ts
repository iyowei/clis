/**
 * `@iyowei/taut` 顶层门禁编排与基线 `--diff` 对比引擎。
 */
import { existsSync, statSync } from 'node:fs';
import { resolve } from 'node:path';

import { detectStacks, safeReadText } from './detect.ts';
import { runArtifactProbe } from './probe-artifact.ts';
import { runCopyProbe } from './probe-copy.ts';
import { runDeadProbe } from './probe-dead.ts';
import { runRuntimeProbe } from './probe-runtime.ts';
import { defaultExec, probeTools } from './tools.ts';
import {
  ALL_DIMENSIONS,
  DEFAULT_DIMENSIONS,
  msg,
  normalizeLocale,
} from './types.ts';
import type {
  TautArtifactMetric,
  TautArtifactSizeDelta,
  TautBaselineDiff,
  TautDimension,
  TautDimensionResult,
  TautFinding,
  TautOptions,
  TautReport,
} from './types.ts';

const MAX_BASELINE_BYTES = 16 * 1024 * 1024;

function computeBaselineDiff(
  baselinePath: string,
  currentDimensions: readonly TautDimensionResult[],
): TautBaselineDiff {
  const absPath = resolve(baselinePath);
  if (!existsSync(absPath)) {
    throw new Error(`Baseline file not found: ${absPath}`);
  }
  const st = statSync(absPath);
  if (st.size > MAX_BASELINE_BYTES) {
    throw new Error(
      `Baseline file exceeds 16 MiB limit (${String(st.size)} bytes): ${absPath}`,
    );
  }
  const text = safeReadText(absPath);
  if (text === null) {
    throw new Error(`Baseline file not readable: ${absPath}`);
  }
  const prev = JSON.parse(text) as {
    dimensions?: ReadonlyArray<{
      findings?: readonly TautFinding[];
      artifacts?: readonly TautArtifactMetric[];
    }>;
  };
  const prevFindings: TautFinding[] = [];
  const prevArtifacts = new Map<string, number>();
  for (const dim of prev.dimensions ?? []) {
    for (const f of dim.findings ?? []) prevFindings.push(f);
    for (const a of dim.artifacts ?? []) prevArtifacts.set(a.name, a.bytes);
  }

  const curFindings: TautFinding[] = [];
  const curArtifacts = new Map<string, number>();
  for (const dim of currentDimensions) {
    for (const f of dim.findings) curFindings.push(f);
    for (const a of dim.artifacts ?? []) curArtifacts.set(a.name, a.bytes);
  }

  const prevIds = new Set(prevFindings.map((f) => f.id));
  const curIds = new Set(curFindings.map((f) => f.id));
  const addedFindings = curFindings.filter((f) => !prevIds.has(f.id));
  const resolvedFindings = prevFindings.filter((f) => !curIds.has(f.id));

  const artifactSizeDeltas: TautArtifactSizeDelta[] = [];
  for (const [name, currentBytes] of curArtifacts.entries()) {
    const baselineBytes = prevArtifacts.get(name);
    if (baselineBytes !== undefined) {
      artifactSizeDeltas.push({
        name,
        baselineBytes,
        currentBytes,
        deltaBytes: currentBytes - baselineBytes,
      });
    }
  }

  return {
    baselinePath: absPath,
    addedFindings,
    resolvedFindings,
    artifactSizeDeltas,
  };
}

export function runTaut(options: TautOptions = {}): TautReport {
  const locale = normalizeLocale(options.locale);
  const targetDir = resolve(options.targetDir ?? process.cwd());
  if (!existsSync(targetDir)) {
    throw new Error(
      msg(
        locale,
        `目标目录不存在: ${targetDir}`,
        `Target directory does not exist: ${targetDir}`,
      ),
    );
  }
  const platform = options.platform ?? process.platform;
  const exec = options.exec ?? defaultExec;
  const strict = options.strict === true;
  let selectedDims: readonly TautDimension[];
  if (options.only && options.only.length > 0) {
    selectedDims = options.only;
  } else if (options.runtime !== undefined) {
    selectedDims = ALL_DIMENSIONS;
  } else {
    selectedDims = DEFAULT_DIMENSIONS;
  }

  const detectedStacks = detectStacks(targetDir, platform);
  const needsTools =
    selectedDims.includes('dead') || selectedDims.includes('artifact');
  const tools = needsTools
    ? probeTools(targetDir, detectedStacks, platform, exec, selectedDims)
    : [];

  const dimensions: TautDimensionResult[] = [];
  for (const dim of selectedDims) {
    if (dim === 'dead') {
      dimensions.push(
        runDeadProbe({
          targetDir,
          detectedStacks,
          tools,
          locale,
          exec,
        }),
      );
    } else if (dim === 'copy') {
      dimensions.push(
        runCopyProbe({
          targetDir,
          detectedStacks,
          locale,
        }),
      );
    } else if (dim === 'artifact') {
      dimensions.push(
        runArtifactProbe({
          targetDir,
          detectedStacks,
          tools,
          locale,
          platform,
          exec,
          homeDir: options.homeDir,
        }),
      );
    } else if (dim === 'runtime') {
      dimensions.push(
        runRuntimeProbe({
          runtime: options.runtime,
          locale,
          platform,
          exec,
        }),
      );
    }
  }

  let errors = 0;
  let warnings = 0;
  let info = 0;
  let skippedDimensions = 0;
  let missingTools = 0;
  for (const d of dimensions) {
    if (d.status === 'skipped') skippedDimensions += 1;
    missingTools += d.missingTools.length;
    for (const f of d.findings) {
      if (f.severity === 'error') errors += 1;
      else if (f.severity === 'warn') warnings += 1;
      else info += 1;
    }
  }

  const diff =
    options.diffPath !== undefined
      ? computeBaselineDiff(options.diffPath, dimensions)
      : undefined;

  let exitCode: 0 | 1 | 3 = 0;
  if (errors > 0) {
    exitCode = 1;
  } else if (strict && missingTools > 0) {
    exitCode = 3;
  } else if (strict && warnings > 0) {
    exitCode = 1;
  }

  const passed = exitCode === 0;
  return {
    ok: passed,
    passed,
    exitCode,
    targetDir,
    platform,
    strict,
    detectedStacks,
    dimensions,
    summary: {
      errors,
      warnings,
      info,
      skippedDimensions,
      missingTools,
      totalFindings: errors + warnings + info,
    },
    ...(diff !== undefined ? { diff } : {}),
  };
}

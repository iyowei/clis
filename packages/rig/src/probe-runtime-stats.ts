/**
 * `rig --runtime` 运行态资源预算采样与裁定 (MemUsage / CPUPerc / 内存增长)。
 */
import { makeRuntimeFinding, shouldRun } from './probe-runtime-shared.ts';
import { pickText } from './rules.ts';
import type {
  ProbeFinding,
  RigDeps,
  RigLocale,
  RigRuntimeTestConfig,
} from './types.ts';

export type RuntimeExecFn = NonNullable<RigDeps['execFile']>;

export interface RuntimeStatsSample {
  readonly memoryBytes: number | null;
  readonly cpuPct: number | null;
}

const SIZE_UNIT_EXPONENTS: Readonly<Record<string, number>> = {
  '': 0,
  K: 1,
  M: 2,
  G: 3,
  T: 4,
  P: 5,
  E: 6,
};

/** 解析容器 stats 体积单位 (kB/MB/GB 十进制, KiB/MiB/GiB 二进制) 为字节 */
export function parseDockerSizeBytes(raw: string): number | null {
  const m = /^([0-9]+(?:\.[0-9]+)?)\s*([kmgtpe]?)(i?)b$/i.exec(raw.trim());
  if (m === null) return null;
  const value = Number(m[1]);
  const exp = SIZE_UNIT_EXPONENTS[m[2]!.toUpperCase()];
  if (!Number.isFinite(value) || exp === undefined) return null;
  const base = m[3] === 'i' ? 1024 : 1000;
  return value * base ** exp;
}

/** 解析 `stats --no-stream --format "{{.MemUsage}}|{{.CPUPerc}}"` 输出 */
export function parseContainerStatsOutput(
  stdout: string,
): RuntimeStatsSample | null {
  const line = stdout
    .split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l.length > 0);
  if (line === undefined) return null;
  const parts = line.split('|');
  const memPart = parts[0]?.trim() ?? '';
  const cpuPart = parts[1]?.trim() ?? '';
  const usedRaw = memPart.split('/')[0]?.trim() ?? '';
  const memoryBytes = parseDockerSizeBytes(usedRaw);
  let cpuPct: number | null = null;
  if (cpuPart !== '' && cpuPart !== '--') {
    const m = /^([0-9]+(?:\.[0-9]+)?)%$/.exec(cpuPart);
    if (m !== null) {
      const parsed = Number(m[1]);
      if (Number.isFinite(parsed)) cpuPct = parsed;
    }
  }
  if (memoryBytes === null && cpuPct === null) return null;
  return { memoryBytes, cpuPct };
}

function round2(value: number): number {
  return Math.round(value * 100) / 100;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function sampleContainerStats(input: {
  readonly execFn: RuntimeExecFn;
  readonly engineBinPath: string;
  readonly containerName: string;
}): Promise<RuntimeStatsSample | null> {
  const res = await input.execFn(
    input.engineBinPath,
    [
      'stats',
      '--no-stream',
      '--format',
      '{{.MemUsage}}|{{.CPUPerc}}',
      input.containerName,
    ],
    { timeoutMs: 15_000 },
  );
  if (res.status !== 0) return null;
  return parseContainerStatsOutput(res.stdout);
}

function pushUnparseableSkips(input: {
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
  readonly detail: string;
}): void {
  const { runtimeCfg, locale, allowedRules, findings, detail } = input;
  const configured: Array<
    readonly [string, boolean, 'container-file' | 'app-code']
  > = [
    [
      '12f:runtime-memory-budget',
      runtimeCfg.memoryLimitMb !== undefined,
      'container-file',
    ],
    [
      '12f:runtime-memory-growth',
      runtimeCfg.memoryGrowthLimitMb !== undefined,
      'app-code',
    ],
    [
      '12f:runtime-cpu-budget',
      runtimeCfg.cpuLimitPct !== undefined,
      'app-code',
    ],
  ];
  for (const [ruleId, wanted, owner] of configured) {
    if (wanted && shouldRun(ruleId, allowedRules)) {
      findings.push(makeRuntimeFinding(ruleId, 'SKIP', locale, detail, owner));
    }
  }
}

function evaluateMemoryBudget(input: {
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
  readonly first: RuntimeStatsSample;
}): void {
  const { runtimeCfg, locale, allowedRules, findings, first } = input;
  if (
    runtimeCfg.memoryLimitMb === undefined ||
    !shouldRun('12f:runtime-memory-budget', allowedRules)
  ) {
    return;
  }
  if (first.memoryBytes === null) {
    pushUnparseableSkips({
      runtimeCfg: {
        ...runtimeCfg,
        memoryGrowthLimitMb: undefined,
        cpuLimitPct: undefined,
      },
      locale,
      allowedRules,
      findings,
      detail: pickText(
        locale,
        '容器 stats 未返回可解析的内存占用',
        'Container stats did not return parseable memory usage',
      ),
    });
    return;
  }
  const usedMb = round2(first.memoryBytes / (1024 * 1024));
  const limitMb = runtimeCfg.memoryLimitMb;
  const ok = usedMb <= limitMb;
  findings.push(
    makeRuntimeFinding(
      '12f:runtime-memory-budget',
      ok ? 'PASS' : 'FAIL',
      locale,
      ok
        ? pickText(
            locale,
            `运行态内存 ${String(usedMb)} MiB <= 预算 ${String(limitMb)} MiB`,
            `Runtime memory ${String(usedMb)} MiB <= budget ${String(limitMb)} MiB`,
          )
        : pickText(
            locale,
            `运行态内存 ${String(usedMb)} MiB 超出预算 ${String(limitMb)} MiB`,
            `Runtime memory ${String(usedMb)} MiB exceeds budget ${String(limitMb)} MiB`,
          ),
      'container-file',
    ),
  );
}

function evaluateCpuBudget(input: {
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
  readonly first: RuntimeStatsSample;
}): void {
  const { runtimeCfg, locale, allowedRules, findings, first } = input;
  if (
    runtimeCfg.cpuLimitPct === undefined ||
    !shouldRun('12f:runtime-cpu-budget', allowedRules)
  ) {
    return;
  }
  if (first.cpuPct === null) {
    pushUnparseableSkips({
      runtimeCfg: {
        memoryLimitMb: undefined,
        memoryGrowthLimitMb: undefined,
        cpuLimitPct: runtimeCfg.cpuLimitPct,
      },
      locale,
      allowedRules,
      findings,
      detail: pickText(
        locale,
        '容器 stats 未返回可解析的 CPU 百分比',
        'Container stats did not return parseable CPU percentage',
      ),
    });
    return;
  }
  const limitPct = runtimeCfg.cpuLimitPct;
  const ok = first.cpuPct <= limitPct;
  findings.push(
    makeRuntimeFinding(
      '12f:runtime-cpu-budget',
      ok ? 'PASS' : 'FAIL',
      locale,
      ok
        ? pickText(
            locale,
            `运行态 CPU ${String(first.cpuPct)}% <= 预算 ${String(limitPct)}%`,
            `Runtime CPU ${String(first.cpuPct)}% <= budget ${String(limitPct)}%`,
          )
        : pickText(
            locale,
            `运行态 CPU ${String(first.cpuPct)}% 超出预算 ${String(limitPct)}%`,
            `Runtime CPU ${String(first.cpuPct)}% exceeds budget ${String(limitPct)}%`,
          ),
      'app-code',
    ),
  );
}

async function evaluateMemoryGrowth(input: {
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
  readonly evidence: Record<string, unknown>;
  readonly first: RuntimeStatsSample;
  readonly sampleSecond: () => Promise<RuntimeStatsSample | null>;
}): Promise<void> {
  const { runtimeCfg, locale, allowedRules, findings, evidence, first } = input;
  const limitMb = runtimeCfg.memoryGrowthLimitMb;
  if (
    limitMb === undefined ||
    !shouldRun('12f:runtime-memory-growth', allowedRules)
  ) {
    return;
  }
  if (first.memoryBytes === null) {
    pushUnparseableSkips({
      runtimeCfg: {
        memoryLimitMb: undefined,
        memoryGrowthLimitMb: limitMb,
        cpuLimitPct: undefined,
      },
      locale,
      allowedRules,
      findings,
      detail: pickText(
        locale,
        '容器 stats 未返回可解析的内存占用',
        'Container stats did not return parseable memory usage',
      ),
    });
    return;
  }
  const intervalMs = Math.min(
    10_000,
    Math.max(100, Math.trunc(runtimeCfg.statsIntervalMs ?? 1000)),
  );
  await sleep(intervalMs);
  const second = await input.sampleSecond();
  if (second === null || second.memoryBytes === null) {
    pushUnparseableSkips({
      runtimeCfg: {
        memoryLimitMb: undefined,
        memoryGrowthLimitMb: limitMb,
        cpuLimitPct: undefined,
      },
      locale,
      allowedRules,
      findings,
      detail: pickText(
        locale,
        '二次采样未能读取容器内存占用',
        'Second stats sample could not read container memory usage',
      ),
    });
    return;
  }
  const growthBytes = second.memoryBytes - first.memoryBytes;
  const growthMb = round2(growthBytes / (1024 * 1024));
  const ok = growthMb <= limitMb;
  evidence.memoryGrowthBytes = growthBytes;
  findings.push(
    makeRuntimeFinding(
      '12f:runtime-memory-growth',
      ok ? 'PASS' : 'FAIL',
      locale,
      ok
        ? pickText(
            locale,
            `采样窗口内内存增长 ${String(growthMb)} MiB <= 稳态上限 ${String(limitMb)} MiB`,
            `Memory growth ${String(growthMb)} MiB <= steady-state limit ${String(limitMb)} MiB`,
          )
        : pickText(
            locale,
            `采样窗口内内存增长 ${String(growthMb)} MiB 超出稳态上限 ${String(limitMb)} MiB`,
            `Memory growth ${String(growthMb)} MiB exceeds steady-state limit ${String(limitMb)} MiB`,
          ),
      'app-code',
    ),
  );
}

export async function collectRuntimeBudgetFindings(input: {
  readonly execFn: RuntimeExecFn;
  readonly engineBinPath: string;
  readonly containerName: string;
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
  readonly evidence: Record<string, unknown>;
}): Promise<void> {
  const { runtimeCfg } = input;
  const anyBudget =
    runtimeCfg.memoryLimitMb !== undefined ||
    runtimeCfg.memoryGrowthLimitMb !== undefined ||
    runtimeCfg.cpuLimitPct !== undefined;
  if (!anyBudget) return;
  const sample = () =>
    sampleContainerStats({
      execFn: input.execFn,
      engineBinPath: input.engineBinPath,
      containerName: input.containerName,
    });
  const first = await sample();
  if (first === null) {
    pushUnparseableSkips({
      runtimeCfg,
      locale: input.locale,
      allowedRules: input.allowedRules,
      findings: input.findings,
      detail: pickText(
        input.locale,
        '无法读取或解析容器 stats 输出，运行态资源预算无法核验',
        'Unable to read or parse container stats output; runtime resource budgets cannot be verified',
      ),
    });
    return;
  }
  if (first.memoryBytes !== null) {
    input.evidence.memoryUsedBytes = first.memoryBytes;
  }
  if (first.cpuPct !== null) {
    input.evidence.cpuPct = first.cpuPct;
  }
  evaluateMemoryBudget({ ...input, first });
  evaluateCpuBudget({ ...input, first });
  await evaluateMemoryGrowth({ ...input, first, sampleSecond: sample });
}

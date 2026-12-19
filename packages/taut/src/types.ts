/**
 * `@iyowei/taut` 核心类型契约与双语消息辅助。
 */

export type TautLocale = 'zh' | 'en';

export type TautStackId =
  'rust' | 'ts-bun' | 'ts-node' | 'swift' | 'macos-native';

export type TautDimension = 'dead' | 'copy' | 'artifact' | 'runtime';

export type TautSeverity = 'error' | 'warn' | 'info';

export type TautToolStatus = 'available' | 'missing' | 'not-applicable';

export interface TautExecResult {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly errorCode?: string;
}

export type TautExecFn = (
  command: string,
  args: readonly string[],
  options?: { readonly cwd?: string; readonly timeoutMs?: number },
) => TautExecResult;

export interface TautFinding {
  readonly id: string;
  readonly dimension: TautDimension;
  readonly severity: TautSeverity;
  readonly rule: string;
  readonly file?: string;
  readonly line?: number;
  readonly message: string;
  readonly hint?: string;
  readonly tool?: string;
}

export interface TautToolInfo {
  readonly id: string;
  readonly dimension: TautDimension;
  readonly stacks: readonly TautStackId[];
  readonly status: TautToolStatus;
  readonly version?: string;
  readonly command?: string;
  readonly installHint: string;
}

export interface TautArtifactMetric {
  readonly name: string;
  readonly path: string;
  readonly bytes: number;
  readonly mtimeMs: number;
  readonly newestSourceMtimeMs: number;
  readonly fresh: boolean;
  readonly arch?: string;
  readonly nonSystemDylibs?: readonly string[];
}

export interface TautDimensionResult {
  readonly dimension: TautDimension;
  readonly status: 'pass' | 'fail' | 'skipped';
  readonly durationMs: number;
  readonly toolsUsed: readonly string[];
  readonly missingTools: readonly TautToolInfo[];
  readonly findings: readonly TautFinding[];
  readonly artifacts?: readonly TautArtifactMetric[];
  readonly runtime?: TautRuntimeMetrics;
  readonly reason?: string;
}

export interface TautDoctorReport {
  readonly ok: true;
  readonly targetDir: string;
  readonly platform: NodeJS.Platform;
  readonly detectedStacks: readonly TautStackId[];
  readonly tools: readonly TautToolInfo[];
  readonly missingCount: number;
}

export interface TautArtifactSizeDelta {
  readonly name: string;
  readonly baselineBytes: number;
  readonly currentBytes: number;
  readonly deltaBytes: number;
}

export interface TautBaselineDiff {
  readonly baselinePath: string;
  readonly addedFindings: readonly TautFinding[];
  readonly resolvedFindings: readonly TautFinding[];
  readonly artifactSizeDeltas: readonly TautArtifactSizeDelta[];
}

export interface TautSummary {
  readonly errors: number;
  readonly warnings: number;
  readonly info: number;
  readonly skippedDimensions: number;
  readonly missingTools: number;
  readonly totalFindings: number;
}

export interface TautReport {
  readonly ok: boolean;
  readonly passed: boolean;
  readonly exitCode: 0 | 1 | 3;
  readonly targetDir: string;
  readonly platform: NodeJS.Platform;
  readonly strict: boolean;
  readonly detectedStacks: readonly TautStackId[];
  readonly dimensions: readonly TautDimensionResult[];
  readonly summary: TautSummary;
  readonly diff?: TautBaselineDiff;
}

export interface TautRuntimeOptions {
  /** 采样已运行进程 PID (与 command 二选一, 同时存在时优先 pid) */
  readonly pid?: number;
  /** 启动并采样的可执行文件路径/名称 (无 shell) */
  readonly command?: string;
  /** 传给 command 的参数数组 */
  readonly args?: readonly string[];
  /** 采样窗口毫秒数 (1000..30000, 默认 5000) */
  readonly sampleWindowMs?: number;
  /** 采样间隔毫秒数 (100..5000, 默认 500) */
  readonly sampleIntervalMs?: number;
  /** 最大常驻内存 RSS 预算 (MiB) */
  readonly maxRssMb?: number;
  /** 最大匿名堆内存 RssAnon 预算 (MiB, Linux /proc 可用时生效) */
  readonly maxAnonMb?: number;
  /** 最大平均 CPU 占用百分比 (单核满载 = 100) */
  readonly maxCpuPct?: number;
  /** 窗口内 RSS 增长上限 (MiB, 默认 16) */
  readonly maxGrowthMb?: number;
}

export interface TautRuntimeMetrics {
  readonly pid: number;
  readonly platform: NodeJS.Platform;
  readonly samples: number;
  readonly windowMs: number;
  readonly rssMbMax: number;
  readonly rssMbLast: number;
  readonly anonMbMax: number | null;
  readonly growthMb: number;
  readonly cpuPctAvg: number;
  readonly threadsMax: number;
}

export interface TautOptions {
  readonly targetDir?: string;
  readonly only?: readonly TautDimension[];
  readonly strict?: boolean;
  readonly diffPath?: string;
  readonly locale?: TautLocale;
  readonly platform?: NodeJS.Platform;
  readonly exec?: TautExecFn;
  readonly homeDir?: string;
  readonly runtime?: TautRuntimeOptions;
}

/** 默认 Phase 1 维度 (runtime 为可选 Phase 2 维度: 未显式请求或未提供 runtime 目标时不强制运行) */
export const DEFAULT_DIMENSIONS: readonly TautDimension[] = [
  'dead',
  'copy',
  'artifact',
] as const;

export const ALL_DIMENSIONS: readonly TautDimension[] = [
  'dead',
  'copy',
  'artifact',
  'runtime',
] as const;

export function msg(locale: TautLocale, zh: string, en: string): string {
  return locale === 'en' ? en : zh;
}

export function normalizeLocale(locale?: string): TautLocale {
  return locale === 'en' ? 'en' : 'zh';
}

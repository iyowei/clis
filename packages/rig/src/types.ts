/**
 * `@iyowei/rig` 核心类型契约 — 严格对齐 External Verifier JSON Protocol v1。
 */

export type RigLocale = 'zh' | 'en';

export type RigProbeId = 'container' | 'compose' | 'twelve-factor' | 'stack';

export type RigStackId = 'bun-ts' | 'node-ts' | 'go' | 'rust' | 'python';

export type RigFindingOwner =
  'app-code' | 'container-file' | 'compose-config' | 'infra-repo' | 'test-env';

export type ProbeStatus = 'PASS' | 'WARN' | 'FAIL' | 'WAIVED' | 'SKIP';

export type RigCheckStatus =
  'pass' | 'warn' | 'fail' | 'waived' | 'skip' | 'disabled';

export type RigPreset = 'quick' | 'ci' | 'full';

export interface WaiverRule {
  readonly ruleId: string;
  readonly reason: string;
  readonly probe?: RigProbeId;
}

export interface RigRuleMeta {
  readonly id: string;
  readonly probe: RigProbeId;
  readonly stack?: RigStackId;
  readonly defaultSeverity: 'FAIL' | 'WARN';
  readonly owner: RigFindingOwner;
  readonly titleZh: string;
  readonly titleEn: string;
  readonly summaryZh: string;
  readonly summaryEn: string;
}

export interface ProbeFinding {
  readonly id: string;
  readonly probe: RigProbeId;
  readonly status: ProbeStatus;
  readonly title: string;
  readonly detail?: string;
  readonly file?: string;
  readonly line?: number;
  readonly service?: string;
  readonly stack?: RigStackId;
  readonly waiverReason?: string;
  readonly owner: RigFindingOwner;
  readonly repro: string;
}

export interface ProbeResult {
  readonly id: RigProbeId;
  readonly status: ProbeStatus;
  readonly durationMs: number;
  readonly metrics: Readonly<Record<string, unknown>>;
  readonly findings: readonly ProbeFinding[];
  readonly evidence: Readonly<Record<string, unknown>>;
  readonly reason?: string;
}

export interface VerdictCheck {
  readonly id: string;
  readonly probe: RigProbeId;
  readonly status: RigCheckStatus;
  readonly title: string;
  readonly detail?: string;
  readonly file?: string;
  readonly line?: number;
  readonly waiverReason?: string;
  readonly owner: RigFindingOwner;
  readonly repro: string;
}

export interface RigVerdict {
  readonly passed: boolean;
  readonly strict: boolean;
  readonly checks: readonly VerdictCheck[];
  readonly failures: readonly VerdictCheck[];
  readonly warnings: readonly VerdictCheck[];
  readonly waived: readonly VerdictCheck[];
  readonly skipped: readonly VerdictCheck[];
  readonly disabled: readonly VerdictCheck[];
  readonly executedCount: number;
}

export interface RigBaselineEntry {
  readonly schemaVersion: 1;
  readonly timestamp: string;
  readonly gitCommit: string | null;
  readonly passed: boolean;
  readonly strict: boolean;
  readonly executedCount: number;
  readonly failedRuleIds: readonly string[];
  readonly warnedRuleIds: readonly string[];
  readonly waivedRuleIds: readonly string[];
  readonly stacks: readonly RigStackId[];
}

export interface RigBaselineDiff {
  readonly previousTimestamp: string;
  readonly previousCommit: string | null;
  readonly currentCommit: string | null;
  readonly newlyFailed: readonly string[];
  readonly fixed: readonly string[];
  readonly newlyWarned: readonly string[];
  readonly regressed: boolean;
}

export interface RigRuntimeTestConfig {
  readonly enabled?: boolean;
  readonly image?: string;
  readonly build?: boolean;
  readonly engine?: 'auto' | 'podman' | 'docker';
  readonly envFile?: string;
  readonly env?: Readonly<Record<string, string>>;
  readonly healthPath?: string;
  readonly port?: number;
  readonly startupWaitMs?: number;
  readonly stopTimeoutSec?: number;
  /** 运行态内存上限 (MiB, 读取 `stats --no-stream` 的 MemUsage) */
  readonly memoryLimitMb?: number;
  /** 采样窗口内允许的内存增长上限 (MiB) */
  readonly memoryGrowthLimitMb?: number;
  /** 运行态平均 CPU 占用上限 (百分比, 单核满载 = 100) */
  readonly cpuLimitPct?: number;
  /** 内存增长二次采样间隔毫秒数 (默认 1000) */
  readonly statsIntervalMs?: number;
}

export interface RigConfig {
  readonly preset?: RigPreset;
  readonly strict?: boolean;
  readonly containerfile?: string;
  readonly compose?: string | readonly string[];
  readonly service?: string;
  readonly only?: readonly RigProbeId[];
  readonly skip?: readonly RigProbeId[];
  readonly stacks?: readonly RigStackId[];
  readonly waivers?: readonly WaiverRule[];
  readonly runtime?: RigRuntimeTestConfig;
}

export interface RigProgressEvent {
  readonly probe: RigProbeId;
  readonly stage: 'start' | 'done';
  readonly detail: string;
}

export interface RigRuntimeExecResult {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
  readonly error?: string;
}

export interface RigDeps {
  readonly now?: () => number;
  readonly execFile?: (
    absBinPath: string,
    args: readonly string[],
    opts: { cwd?: string; timeoutMs?: number },
  ) => Promise<RigRuntimeExecResult>;
  readonly resolveBin?: (name: string) => string | null;
}

export interface RunRigOptions {
  readonly cwd?: string;
  readonly targetDir?: string;
  readonly configPath?: string;
  readonly containerfile?: string;
  readonly composePaths?: readonly string[];
  readonly service?: string;
  readonly preset?: RigPreset;
  readonly only?: readonly RigProbeId[];
  readonly skip?: readonly RigProbeId[];
  readonly rules?: readonly string[];
  readonly stacks?: readonly RigStackId[];
  readonly waivers?: readonly WaiverRule[];
  readonly strict?: boolean;
  readonly runtime?: boolean;
  readonly image?: string;
  readonly saveBaseline?: boolean;
  readonly diffBaseline?: boolean;
  readonly baselineCacheDir?: string;
  readonly locale?: RigLocale;
  readonly onProgress?: (evt: RigProgressEvent) => void;
  readonly deps?: RigDeps;
}

export interface RigReport {
  readonly schemaVersion: 1;
  readonly tool: 'rig';
  readonly timestamp: string;
  readonly durationMs: number;
  readonly targetDir: string;
  readonly gitCommit: string | null;
  readonly preset: RigPreset;
  readonly strict: boolean;
  readonly passed: boolean;
  readonly detectedStacks: readonly RigStackId[];
  readonly rules?: readonly string[];
  readonly probes: readonly ProbeResult[];
  readonly verdict: RigVerdict;
  readonly baselineDiff?: RigBaselineDiff;
}

export interface RigDoctorReport {
  readonly schemaVersion: 1;
  readonly tool: 'rig';
  readonly runtime: {
    readonly name: 'bun' | 'node';
    readonly version: string;
    readonly platform: string;
  };
  readonly engines: {
    readonly podman: string | null;
    readonly docker: string | null;
  };
  readonly optionalTools: {
    readonly hadolint: string | null;
    readonly trivy: string | null;
  };
  readonly target: {
    readonly dir: string;
    readonly configPath: string | null;
    readonly detectedStacks: readonly RigStackId[];
    readonly containerfile: string | null;
    readonly composeFiles: readonly string[];
  };
}

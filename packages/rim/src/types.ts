/**
 * `@iyowei/rim` 运行时报告、五大探针结果、基线对比、体检与可注入依赖类型契约 (`types.ts`)。
 */
import type {
  LighthouseConsoleErrorItem,
  LighthouseDeprecationItem,
  LighthouseLcpElementSummary,
  LighthouseOpportunityAuditId,
  LighthouseOpportunityItem,
  LighthouseSourceLocation,
} from './lighthouse-diagnostics.ts';
import type { RimLocale } from './locale.ts';
import type {
  AuditPreset,
  BuiltinAxeAuditResult,
  BuiltinTlsAuditResult,
  DeviceMode,
  FindingOwner,
  GateCheckStatus,
  GateKind,
  LighthousePreset,
  LighthouseThresholds,
  PerfDeviceThresholdsConfig,
  ProbeId,
  ProbeStatus,
  RimDoctorReport,
  RimRuntimeInfo,
  SiteProfile,
  SmokeGateConfig,
  SmokeStep,
} from './types-config.ts';

export type {
  LighthouseConsoleErrorItem,
  LighthouseDeprecationItem,
  LighthouseLcpElementSummary,
  LighthouseOpportunityAuditId,
  LighthouseOpportunityItem,
  LighthouseSourceLocation,
};

export type * from './types-config.ts';

export interface RunningTarget {
  readonly url: string;
  readonly origin: string;
  readonly mode: 'url' | 'static' | 'module' | 'command';
  readonly detail: string;
  readonly isLocal: boolean;
  readonly stop: () => Promise<void>;
}

/** 统一探针发现项 */
export interface ProbeFinding {
  readonly id: string;
  readonly probe: ProbeId;
  readonly status: ProbeStatus;
  readonly title: string;
  readonly detail?: string;
  readonly value?: string | number | null;
  readonly threshold?: string | number;
  readonly waiverReason?: string;
  readonly route?: string;
  readonly device?: DeviceMode;
  readonly owner?: FindingOwner;
  readonly repro?: string;
}

/** 五大探针统一返回载荷 (`id / status / durationMs / metrics / findings[] / evidence`) */
export interface ProbeResult {
  readonly id: ProbeId;
  readonly status: ProbeStatus;
  readonly durationMs: number;
  readonly metrics: Readonly<Record<string, unknown>>;
  readonly findings: readonly ProbeFinding[];
  readonly evidence: Readonly<Record<string, unknown>>;
  readonly reason?: string;
}

export interface HttpRouteProbeResult {
  readonly url: string;
  readonly path: string;
  readonly method: 'GET' | 'HEAD';
  readonly status: number;
  readonly ttfbMs: number;
  readonly contentEncoding: string | null;
  /** 线缆字节数 (仅在配置 maxWireBytes 时测量) */
  readonly wireBytes?: number;
  readonly headers: Readonly<Record<string, string>>;
  readonly missingRequiredHeaders: readonly string[];
  readonly missingWarnHeaders: readonly string[];
  readonly passed: boolean;
  readonly failureReason?: string;
}

export interface HttpGateResult {
  readonly status: GateCheckStatus;
  readonly routes: readonly HttpRouteProbeResult[];
  readonly elapsedMs: number;
  readonly reason?: string;
}

export interface LighthouseLongTask {
  readonly url: string;
  readonly startMs: number;
  readonly durationMs: number;
}

export interface LighthouseMainThreadItem {
  readonly groupLabel: string;
  readonly durationMs: number;
}

export interface LighthouseBootupItem {
  readonly url: string;
  readonly totalMs: number;
  readonly scriptingMs: number;
}

export interface LighthouseFinding {
  readonly id: string;
  readonly title: string;
  readonly score: number | null;
  readonly displayValue: string;
  readonly waived?: boolean;
  readonly waiverReason?: string;
  readonly owner?: FindingOwner;
}

export interface PerfStabilizationSample {
  readonly attempt: number;
  readonly performance: number | null;
  readonly longTasks: number;
  readonly tbtMs: number | null;
  readonly clsValue: number | null;
  readonly passed: boolean;
  readonly elapsedMs: number;
}

export interface PerfStabilizationInfo {
  readonly retriesConfigured: number;
  readonly attempts: number;
  readonly retried: boolean;
  readonly stabilized: boolean;
  readonly triggeredRules: readonly string[];
  readonly samples: readonly PerfStabilizationSample[];
}

export interface LighthouseMetrics {
  readonly fcp: string;
  readonly lcp: string;
  readonly tbt: string;
  readonly tbtMs: number | null;
  readonly cls: string;
  readonly clsValue: number | null;
  readonly si: string;
  readonly ttfb: string;
  readonly ttfbMs: number | null;
}

export interface LighthousePresetSummary {
  readonly preset: LighthousePreset;
  readonly route?: string;
  readonly url?: string;
  readonly scores: Readonly<Record<string, number | null>>;
  readonly metrics: LighthouseMetrics;
  readonly longTasks: readonly LighthouseLongTask[];
  readonly longTasksAuditPresent: boolean;
  readonly mainThreadTop: readonly LighthouseMainThreadItem[];
  readonly bootupTop: readonly LighthouseBootupItem[];
  readonly findings: readonly LighthouseFinding[];
  readonly lcpElement?: LighthouseLcpElementSummary;
  readonly opportunities?: readonly LighthouseOpportunityItem[];
  readonly deprecations?: readonly LighthouseDeprecationItem[];
  readonly consoleErrors?: readonly LighthouseConsoleErrorItem[];
  readonly passedAuditIds?: readonly string[];
  readonly runtimeError?: { readonly code?: string; readonly message: string };
  readonly stabilization?: PerfStabilizationInfo;
  readonly htmlPath?: string;
  readonly jsonPath?: string;
  readonly elapsedMs: number;
}

/** 预留给 sitespeed.io / Browsertime 等扩展性能引擎的统一适配器接口 */
export interface PerfAdapterInput {
  readonly url: string;
  readonly route: string;
  readonly device: DeviceMode;
  readonly chromePath: string;
  readonly coldGpu: boolean;
  readonly cpuSlowdown: number | null;
  readonly outDir: string;
  readonly writeReports: boolean;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
}

export interface PerfAdapterOutput {
  readonly summary: LighthousePresetSummary;
  readonly extraMetrics?: Readonly<Record<string, unknown>>;
}

export interface PerfRunnerAdapter {
  readonly name: string;
  readonly run: (input: PerfAdapterInput) => Promise<PerfAdapterOutput>;
}

export interface SmokeStepResult {
  readonly index: number;
  readonly action: SmokeStep['action'];
  readonly label: string;
  readonly passed: boolean;
  readonly elapsedMs: number;
  readonly error?: string;
}

export interface SmokeFailedRequest {
  readonly url: string;
  readonly status: number;
  readonly reason: string;
}

export interface SmokeGateResult {
  readonly status: GateCheckStatus;
  readonly mode: 'cdp' | 'command' | 'disabled';
  readonly finalUrl?: string;
  readonly pageExceptions: readonly string[];
  readonly consoleErrors: readonly string[];
  readonly failedRequests: readonly SmokeFailedRequest[];
  readonly steps: readonly SmokeStepResult[];
  readonly elapsedMs: number;
  readonly reason?: string;
}

export interface GateCheckItem {
  readonly id: string;
  readonly gate: GateKind;
  readonly status: GateCheckStatus;
  readonly code?: string;
  readonly message: string;
  readonly waiverReason?: string;
  readonly owner?: FindingOwner;
  readonly repro?: string;
}

export interface GateVerdict {
  readonly passed: boolean;
  readonly strict: boolean;
  readonly checks: readonly GateCheckItem[];
  readonly failures: readonly GateCheckItem[];
  readonly warnings: readonly GateCheckItem[];
  readonly waived: readonly GateCheckItem[];
  readonly skipped: readonly GateCheckItem[];
  readonly disabled: readonly GateCheckItem[];
  readonly executedCount: number;
}

/** 历史水位线单条 JSONL 记录 */
export interface BaselineDeviceMetrics {
  readonly performance: number | null;
  readonly accessibility: number | null;
  readonly bestPractices: number | null;
  readonly seo: number | null;
  readonly longTasks: number;
  readonly tbtMs: number | null;
  readonly cls: number | null;
}

export interface BaselineEntry {
  readonly schemaVersion: 1;
  readonly timestamp: string;
  readonly targetUrl: string;
  readonly host: string;
  readonly preset: AuditPreset;
  readonly passed: boolean;
  readonly gitCommit?: string | null;
  readonly runtime?: RimRuntimeInfo;
  readonly metrics: {
    readonly htmlBrBytes?: number | null;
    readonly totalCriticalBrBytes?: number | null;
    readonly ttfbMs?: number | null;
    readonly mobile?: BaselineDeviceMetrics;
    readonly desktop?: BaselineDeviceMetrics;
    readonly secWarnings?: number;
    readonly secFailures?: number;
    readonly loadRps?: number | null;
    readonly loadP95Ms?: number | null;
  };
}

export interface BaselineDeltaItem {
  readonly metric: string;
  readonly before: number | null;
  readonly after: number | null;
  readonly delta: number | null;
  readonly unit: string;
  readonly direction: 'improved' | 'regressed' | 'unchanged';
}

export interface BaselineDiffResult {
  readonly host: string;
  readonly previousTimestamp: string | null;
  readonly currentTimestamp: string;
  readonly previousGitCommit?: string | null;
  readonly currentGitCommit?: string | null;
  readonly deltas: readonly BaselineDeltaItem[];
  readonly regressedCount: number;
  readonly improvedCount: number;
}

export interface RimProgressEvent {
  readonly phase:
    | 'bridge'
    | 'proto'
    | 'sec'
    | 'http'
    | 'chrome'
    | 'perf'
    | 'lighthouse'
    | 'quality'
    | 'smoke'
    | 'load'
    | 'baseline'
    | 'html'
    | 'done';
  readonly detail: string;
}

export interface RunRimOptions {
  readonly cwd?: string;
  readonly configPath?: string;
  readonly url?: string;
  readonly local?: boolean;
  readonly path?: string;
  readonly paths?: readonly string[];
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly preset?: AuditPreset;
  readonly siteProfile?: SiteProfile;
  readonly devices?: readonly DeviceMode[];
  readonly presets?: readonly LighthousePreset[];
  readonly only?: readonly GateKind[];
  readonly skip?: readonly GateKind[];
  readonly rules?: readonly string[];
  readonly strict?: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly minPerf?: number;
  readonly minA11y?: number;
  readonly minBp?: number;
  readonly minSeo?: number;
  readonly maxLongTasks?: number;
  readonly maxTbtMs?: number;
  readonly maxCls?: number;
  readonly deviceThresholds?: Partial<
    Record<DeviceMode, PerfDeviceThresholdsConfig>
  >;
  readonly cpuSlowdown?: number | null;
  readonly coldGpu?: boolean;
  readonly noiseRetries?: number;
  readonly outDir?: string;
  readonly writeReports?: boolean;
  readonly htmlReportPath?: string;
  readonly saveBaseline?: boolean;
  readonly diffBaseline?: boolean;
  readonly baselineCacheDir?: string;
  readonly allowLoad?: boolean;
  readonly chromePath?: string;
  readonly timeoutMs?: number;
  readonly locale?: RimLocale;
  readonly signal?: AbortSignal;
  readonly onProgress?: (event: RimProgressEvent) => void;
}

export interface RimReport {
  readonly targetUrl: string;
  readonly routes: readonly string[];
  readonly preset: AuditPreset;
  readonly siteProfile: SiteProfile;
  readonly devices: readonly DeviceMode[];
  readonly rules?: readonly string[];
  readonly bridge: {
    readonly mode: RunningTarget['mode'];
    readonly detail: string;
  };
  readonly configPath: string | null;
  readonly runtime: RimRuntimeInfo;
  readonly strict: boolean;
  readonly passed: boolean;
  readonly thresholds: LighthouseThresholds;
  readonly deviceThresholds: Readonly<Record<DeviceMode, LighthouseThresholds>>;
  readonly probes: readonly ProbeResult[];
  readonly disabledProbes: readonly ProbeId[];
  readonly http: HttpGateResult;
  readonly lighthouse: {
    readonly status: GateCheckStatus;
    readonly summaries: readonly LighthousePresetSummary[];
    readonly reason?: string;
  };
  readonly smoke: SmokeGateResult;
  readonly verdict: GateVerdict;
  readonly htmlReportPath?: string;
  readonly baselineSavedPath?: string;
  readonly baselineDiff?: BaselineDiffResult;
  readonly elapsedMs: number;
}

export interface LighthouseRunnerInput {
  readonly url: string;
  readonly port: number;
  readonly preset: LighthousePreset;
  readonly locale: RimLocale;
  readonly cpuSlowdown: number | null;
  readonly writeReports: boolean;
  readonly signal?: AbortSignal;
}

export interface LighthouseRunnerOutput {
  readonly lhr: Record<string, unknown>;
  readonly htmlReport?: string;
  readonly jsonReport?: string;
}

export interface ChromeSession {
  readonly port: number;
  readonly chromePath: string;
  readonly cleanup: () => Promise<void>;
}

export interface RimDeps {
  readonly fetchFn?: typeof fetch;
  readonly resolveChrome?: (explicitPath?: string) => {
    path: string | null;
    source: RimDoctorReport['chrome']['source'];
  };
  readonly launchChromeFn?: (options: {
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
  readonly runSmokeFn?: (input: {
    targetUrl: string;
    chromePath: string;
    config: SmokeGateConfig;
    cwd?: string;
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<SmokeGateResult>;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
  readonly probeBinVersion?: (
    binPath: string,
    args: readonly string[],
  ) => string | null;
  readonly tlsAuditFn?: (input: {
    targetUrl: string;
    allowLoopback: boolean;
    minCertDays?: number;
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinTlsAuditResult>;
  readonly axeRunner?: (input: {
    targetUrl: string;
    axeTags?: readonly string[];
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinAxeAuditResult>;
}

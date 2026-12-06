/**
 * `@iyowei/site-gate` 公共配置、桥接、审计摘要、门禁裁定与可注入依赖类型契约。
 */
import type { SiteGateLocale } from './locale.ts';

export type GateKind = 'http' | 'lighthouse' | 'smoke';
export type LighthousePreset = 'mobile' | 'desktop';
export type GateCheckStatus = 'pass' | 'warn' | 'fail' | 'skip' | 'disabled';
export type BridgeType = 'auto' | 'static' | 'module' | 'command';
export type ModuleExportKind = 'auto' | 'fetch' | 'factory' | 'server';

export interface BridgeConfig {
  readonly type: BridgeType;
  /** 静态目录路径 (type='static' 或 auto 回退) */
  readonly dir?: string;
  /** 可选站点子路径前缀 (如 '/bridge') */
  readonly basePath?: string;
  /** 静态服务是否对非资源路径回退 index.html (默认 true) */
  readonly spaFallback?: boolean;
  /** 进程内模块桥接文件路径 (type='module') */
  readonly entry?: string;
  /** 模块导出名 (如 'createBlankApp' / 'handleRequest') */
  readonly export?: string;
  /** 导出形态 ('auto' | 'fetch' | 'factory' | 'server') */
  readonly exportKind?: ModuleExportKind;
  /** 模块启动前钩子导出名 (如 'clearServerCaches') */
  readonly beforeStart?: string;
  /** 启动前必须存在的相对产物文件列表 (如 ['dist/web/index.html']) */
  readonly requireFiles?: readonly string[];
  /** 外部命令桥接参数数组 (type='command', 零 shell) */
  readonly argv?: readonly string[];
  /** 外部命令桥接单串 (无 shell 元字符时自动分词) */
  readonly command?: string;
  /** 外部命令就绪探测路径 (默认 '/') */
  readonly readyPath?: string;
  /** 外部命令就绪等待上限毫秒数 (默认 15_000) */
  readonly readyTimeoutMs?: number;
  /** 附加环境变量 (仅注入命令桥接子进程) */
  readonly env?: Readonly<Record<string, string>>;
}

export interface LighthouseThresholds {
  readonly performance: number;
  readonly accessibility: number;
  readonly bestPractices: number;
  readonly seo: number;
  readonly maxLongTasks: number;
  readonly maxTbtMs?: number;
  readonly maxCls?: number;
}

export interface HttpRouteCheck {
  readonly path: string;
  readonly method?: 'GET' | 'HEAD';
  readonly expectStatus?: number;
  readonly expectEncoding?: 'br' | 'gzip' | 'any';
  readonly requireHeaders?: readonly string[];
  readonly maxTtfbMs?: number;
}

export interface HttpGateConfig {
  readonly enabled?: boolean;
  readonly maxTtfbMs?: number;
  readonly requireEncoding?: 'br' | 'gzip' | 'any';
  readonly requireSecurityHeaders?: readonly string[];
  readonly warnSecurityHeaders?: readonly string[];
  readonly routes?: readonly HttpRouteCheck[];
}

export type SmokeStep =
  | {
      readonly action: 'viewport';
      readonly width: number;
      readonly height: number;
      readonly mobile?: boolean;
      readonly deviceScaleFactor?: number;
      readonly label?: string;
    }
  | {
      readonly action: 'navigate';
      readonly path: string;
      readonly label?: string;
    }
  | {
      readonly action: 'waitUntil';
      readonly expr: string;
      readonly timeoutMs?: number;
      readonly label?: string;
    }
  | {
      readonly action: 'click';
      readonly selector: string;
      readonly label?: string;
    }
  | {
      readonly action: 'setValue';
      readonly selector: string;
      readonly value: string;
      readonly event?: 'input' | 'change';
      readonly label?: string;
    }
  | {
      readonly action: 'assert';
      readonly expr: string;
      readonly expected?: string | number | boolean;
      readonly includes?: string;
      readonly label?: string;
    };

export interface SmokeGateConfig {
  readonly enabled?: boolean;
  readonly viewport?: {
    readonly width: number;
    readonly height: number;
    readonly mobile?: boolean;
  };
  readonly waitReadyTimeoutMs?: number;
  readonly failOnConsoleError?: boolean;
  readonly failOnPageError?: boolean;
  readonly failOnRequestError?: boolean;
  readonly ignoreRequestPaths?: readonly string[];
  readonly steps?: readonly SmokeStep[];
  /** 可选外部 E2E 命令桥接 (零 shell 参数数组) */
  readonly argv?: readonly string[];
}

export interface SiteGateConfig {
  readonly schemaVersion?: 1;
  readonly url?: string;
  readonly path?: string;
  readonly bridge?: BridgeConfig;
  readonly presets?: readonly LighthousePreset[];
  readonly thresholds?: Partial<LighthouseThresholds>;
  readonly http?: HttpGateConfig;
  readonly smoke?: SmokeGateConfig;
  readonly outDir?: string;
  readonly writeReports?: boolean;
  readonly coldGpu?: boolean;
  readonly cpuSlowdown?: number | null;
  readonly strict?: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly timeoutMs?: number;
}

export interface RunningTarget {
  readonly url: string;
  readonly origin: string;
  readonly mode: 'url' | 'static' | 'module' | 'command';
  readonly detail: string;
  readonly stop: () => Promise<void>;
}

export interface HttpRouteProbeResult {
  readonly url: string;
  readonly path: string;
  readonly method: 'GET' | 'HEAD';
  readonly status: number;
  readonly ttfbMs: number;
  readonly contentEncoding: string | null;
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
  readonly scores: Readonly<Record<string, number | null>>;
  readonly metrics: LighthouseMetrics;
  readonly longTasks: readonly LighthouseLongTask[];
  readonly longTasksAuditPresent: boolean;
  readonly mainThreadTop: readonly LighthouseMainThreadItem[];
  readonly bootupTop: readonly LighthouseBootupItem[];
  readonly findings: readonly LighthouseFinding[];
  readonly runtimeError?: { readonly code?: string; readonly message: string };
  readonly htmlPath?: string;
  readonly jsonPath?: string;
  readonly elapsedMs: number;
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
}

export interface GateVerdict {
  readonly passed: boolean;
  readonly strict: boolean;
  readonly checks: readonly GateCheckItem[];
  readonly failures: readonly GateCheckItem[];
  readonly warnings: readonly GateCheckItem[];
  readonly skipped: readonly GateCheckItem[];
  readonly disabled: readonly GateCheckItem[];
  readonly executedCount: number;
}

export interface SiteGateProgressEvent {
  readonly phase:
    'bridge' | 'http' | 'chrome' | 'lighthouse' | 'smoke' | 'done';
  readonly detail: string;
}

export interface RunSiteGateOptions {
  readonly cwd?: string;
  readonly configPath?: string;
  readonly url?: string;
  readonly path?: string;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly presets?: readonly LighthousePreset[];
  readonly only?: readonly GateKind[];
  readonly skip?: readonly GateKind[];
  readonly strict?: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly minPerf?: number;
  readonly minA11y?: number;
  readonly minBp?: number;
  readonly minSeo?: number;
  readonly maxLongTasks?: number;
  readonly maxTbtMs?: number;
  readonly maxCls?: number;
  readonly cpuSlowdown?: number | null;
  readonly coldGpu?: boolean;
  readonly outDir?: string;
  readonly writeReports?: boolean;
  readonly chromePath?: string;
  readonly timeoutMs?: number;
  readonly locale?: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly onProgress?: (event: SiteGateProgressEvent) => void;
}

export interface SiteGateRuntimeInfo {
  readonly name: 'bun' | 'node';
  readonly version: string;
  readonly platform: NodeJS.Platform;
  readonly arch: string;
}

export interface SiteGateReport {
  readonly targetUrl: string;
  readonly bridge: {
    readonly mode: RunningTarget['mode'];
    readonly detail: string;
  };
  readonly configPath: string | null;
  readonly runtime: SiteGateRuntimeInfo;
  readonly strict: boolean;
  readonly passed: boolean;
  readonly thresholds: LighthouseThresholds;
  readonly http: HttpGateResult;
  readonly lighthouse: {
    readonly status: GateCheckStatus;
    readonly summaries: readonly LighthousePresetSummary[];
    readonly reason?: string;
  };
  readonly smoke: SmokeGateResult;
  readonly verdict: GateVerdict;
  readonly elapsedMs: number;
}

export interface SiteGateDoctorReport {
  readonly runtime: SiteGateRuntimeInfo;
  readonly lighthouse: {
    readonly available: boolean;
    readonly version: string | null;
    readonly resolvedPath: string | null;
    readonly error?: string;
  };
  readonly chrome: {
    readonly available: boolean;
    readonly path: string | null;
    readonly source: 'option' | 'env' | 'standard' | 'path' | 'none';
  };
  readonly config: {
    readonly path: string | null;
    readonly valid: boolean;
    readonly error?: string;
  };
  readonly defaultBridge: {
    readonly detected: boolean;
    readonly mode: 'url' | 'static' | 'module' | 'command' | 'none';
    readonly detail: string;
  };
}

/** 可编程 Lighthouse 运行函数最小契约 (允许单测无浏览器注入) */
export interface LighthouseRunnerInput {
  readonly url: string;
  readonly port: number;
  readonly preset: LighthousePreset;
  readonly locale: SiteGateLocale;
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

export interface SiteGateDeps {
  readonly fetchFn?: typeof fetch;
  readonly resolveChrome?: (explicitPath?: string) => {
    path: string | null;
    source: SiteGateDoctorReport['chrome']['source'];
  };
  readonly launchChromeFn?: (options: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly lighthouseRunner?: (
    input: LighthouseRunnerInput,
  ) => Promise<LighthouseRunnerOutput>;
  readonly runSmokeFn?: (input: {
    targetUrl: string;
    chromePath: string;
    config: SmokeGateConfig;
    cwd?: string;
    timeoutMs: number;
    locale: SiteGateLocale;
    signal?: AbortSignal;
  }) => Promise<SmokeGateResult>;
}

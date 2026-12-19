/**
 * `@iyowei/rim` 公共配置、桥接、预算、豁免与单探针配置类型定义 (`types-config.ts`)。
 */

/** 五大统一探针标识 */
export type ProbeId = 'proto' | 'sec' | 'perf' | 'quality' | 'load';
/** 发现项责任归属分类 (AI 分诊与路由协议字段) */
export type FindingOwner =
  'app-code' | 'edge-config' | 'infra-tls' | 'third-party' | 'test-env';
/** 统一探针状态 (PASS | WARN | FAIL | WAIVED | SKIP) */
export type ProbeStatus = 'PASS' | 'WARN' | 'FAIL' | 'WAIVED' | 'SKIP';
/** 门禁预设档位: quick (零外依 proto+sec) | ci (proto+sec+perf+可选smoke) | full (全量已就绪探针) */
export type AuditPreset = 'quick' | 'ci' | 'full';
/** 浏览器/Lighthouse 设备档位 */
export type DeviceMode = 'mobile' | 'desktop';
/** 显式站点画像 (默认 landing 最严; 绝不自动降标) */
export type SiteProfile = 'landing' | 'app' | 'docs-spa';

/** 兼容旧类型别名 */
export type LighthousePreset = DeviceMode;
export type GateKind = ProbeId | 'http' | 'lighthouse' | 'smoke';
export type GateCheckStatus =
  'pass' | 'warn' | 'fail' | 'waived' | 'skip' | 'disabled';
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
  /** 缺少前置构建产物时的明确修复提示 (如 "请先执行 bun run build") */
  readonly requireFilesHint?: string;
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

/** `.rim.json` 标准本地生产等效服务配置 */
export interface LocalServerConfig {
  readonly requireFiles?: readonly string[];
  readonly requireFilesHint?: string;
  readonly startCommand?: readonly string[];
  readonly port?: number | 'auto';
  readonly healthPath?: string;
  readonly startupTimeoutMs?: number;
  readonly env?: Readonly<Record<string, string>>;
  readonly bridge?: BridgeConfig;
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

export interface LighthouseBudgetConfig extends Partial<LighthouseThresholds> {
  readonly minPerf?: number;
  readonly minA11y?: number;
  readonly minBp?: number;
  readonly minSeo?: number;
}

/** 分端性能阈值覆盖 (`perf.mobile` / `perf.desktop`) */
export type PerfDeviceThresholdsConfig = LighthouseBudgetConfig;

export interface BudgetsConfig {
  readonly htmlBrBytes?: number;
  readonly totalCriticalBrBytes?: number;
  readonly lighthouse?: LighthouseBudgetConfig;
}

/** 显式规则豁免声明 (报告中标 WAIVED 并展示理由) */
export interface WaiverRule {
  readonly ruleId: string;
  readonly reason: string;
  readonly probe?: ProbeId;
}

export interface HttpRouteCheck {
  readonly path: string;
  readonly method?: 'GET' | 'HEAD';
  readonly expectStatus?: number;
  readonly expectEncoding?: 'br' | 'gzip' | 'any';
  readonly requireHeaders?: readonly string[];
  readonly maxTtfbMs?: number;
  /** 单路由响应线缆字节上限 (按实际传输字节核验, 超出即失败) */
  readonly maxWireBytes?: number;
}

export interface HttpGateConfig {
  readonly enabled?: boolean;
  readonly maxTtfbMs?: number;
  readonly requireEncoding?: 'br' | 'gzip' | 'any';
  readonly requireSecurityHeaders?: readonly string[];
  readonly warnSecurityHeaders?: readonly string[];
  readonly routes?: readonly HttpRouteCheck[];
}

export interface ProtoProbeConfig {
  readonly enabled?: boolean;
  readonly check304?: boolean;
  readonly checkPreloads?: boolean;
  readonly checkH2H3?: boolean;
  readonly h2h3TimeoutMs?: number;
}

export interface SecProbeConfig {
  readonly enabled?: boolean;
  readonly checkCsp?: boolean;
  readonly checkTls?: boolean;
  readonly tlsMinCertDays?: number;
  readonly requireHeaders?: readonly string[];
  readonly warnHeaders?: readonly string[];
  readonly forbidHeaders?: readonly string[];
  readonly runTestssl?: boolean;
}

export interface PerfProbeConfig {
  readonly enabled?: boolean;
  /** 噪声指标边缘失败时的自动串行重跑上限 (0-5, 默认 1) */
  readonly noiseRetries?: number;
  /** 移动端分端阈值覆盖 (优先于全局 budgets.lighthouse / thresholds 与 siteProfile) */
  readonly mobile?: PerfDeviceThresholdsConfig;
  /** 桌面端分端阈值覆盖 (优先于全局 budgets.lighthouse / thresholds 与 siteProfile) */
  readonly desktop?: PerfDeviceThresholdsConfig;
}

export interface QualityProbeConfig {
  readonly enabled?: boolean;
  readonly checkLinks?: boolean;
  readonly checkExternalLinks?: boolean;
  readonly checkAnchors?: boolean;
  readonly checkAxe?: boolean;
  readonly axeTags?: readonly string[];
  readonly maxLinks?: number;
  readonly maxExternalLinks?: number;
  readonly runAxe?: boolean;
  readonly runLychee?: boolean;
  readonly smoke?: SmokeGateConfig;
}

export interface LoadProbeConfig {
  readonly enabled?: boolean;
  readonly concurrency?: number;
  readonly durationMs?: number;
  readonly maxRequests?: number;
  readonly runner?: 'builtin' | 'auto' | 'h2load' | 'oha';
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
  readonly argv?: readonly string[];
}

export interface RimConfig {
  readonly schemaVersion?: 1;
  readonly name?: string;
  readonly baseUrl?: string;
  readonly url?: string;
  readonly routes?: readonly string[];
  readonly path?: string;
  readonly preset?: AuditPreset;
  /** 显式站点画像 (默认 'landing' 最严; 仅显式声明生效并写入报告 runtime.profile) */
  readonly siteProfile?: SiteProfile;
  readonly devices?: readonly DeviceMode[];
  readonly presets?: readonly LighthousePreset[];
  readonly local?: LocalServerConfig;
  readonly bridge?: BridgeConfig;
  readonly budgets?: BudgetsConfig;
  readonly thresholds?: Partial<LighthouseThresholds>;
  readonly waivers?: readonly WaiverRule[];
  readonly proto?: ProtoProbeConfig;
  readonly sec?: SecProbeConfig;
  readonly perf?: PerfProbeConfig;
  readonly quality?: QualityProbeConfig;
  readonly load?: LoadProbeConfig;
  readonly http?: HttpGateConfig;
  readonly smoke?: SmokeGateConfig;
  readonly outDir?: string;
  readonly writeReports?: boolean;
  readonly coldGpu?: boolean;
  readonly cpuSlowdown?: number | null;
  readonly noiseRetries?: number;
  readonly strict?: boolean;
  readonly strictAllowSkip?: readonly string[];
  readonly timeoutMs?: number;
}

export type TlsProtocolProbeState =
  'offered' | 'rejected' | 'client-unsupported' | 'error';

export interface TlsCertSummary {
  readonly subject: string;
  readonly issuer: string;
  readonly validFrom: string;
  readonly validTo: string;
  readonly daysRemaining: number | null;
  readonly notYetValid: boolean;
  readonly authorized: boolean;
  readonly authorizationError: string | null;
  readonly keyType: 'RSA' | 'EC' | null;
  readonly keyBits: number | null;
  readonly curve: string | null;
  readonly sanCount: number;
  readonly fingerprint256: string | null;
  readonly chainLength: number;
}

export interface BuiltinTlsAuditResult {
  readonly status: 'PASS' | 'WARN' | 'FAIL' | 'SKIP';
  readonly engine: 'node:tls';
  readonly host: string;
  readonly port: number;
  readonly pinnedIp?: string;
  readonly negotiatedProtocol?: string | null;
  readonly negotiatedCipher?: string | null;
  readonly alpnProtocol?: string | null;
  readonly tls13: TlsProtocolProbeState;
  readonly tls12: TlsProtocolProbeState;
  readonly tls11: TlsProtocolProbeState;
  readonly tls10: TlsProtocolProbeState;
  readonly cert?: TlsCertSummary;
  readonly weakCipher?: boolean;
  readonly weakKey?: boolean;
  readonly vulnerableItems: readonly string[];
  readonly warnings: readonly string[];
  readonly durationMs: number;
  readonly reason?: string;
}

export interface AxeViolationSummary {
  readonly id: string;
  readonly impact: 'critical' | 'serious' | 'moderate' | 'minor' | 'unknown';
  readonly help: string;
  readonly helpUrl?: string;
  readonly nodeCount: number;
  readonly sampleTargets: readonly string[];
}

export interface BuiltinAxeAuditResult {
  readonly status: 'PASS' | 'WARN' | 'FAIL' | 'SKIP';
  readonly engine: 'bundled-axe-core' | 'external-axe';
  readonly axeVersion?: string | null;
  readonly violationCount: number;
  readonly incompleteCount: number;
  readonly passCount: number;
  readonly passedRuleIds?: readonly string[];
  readonly violations: readonly AxeViolationSummary[];
  readonly durationMs: number;
  readonly binPath?: string;
  readonly reason?: string;
}

export interface DoctorBuiltinCapability {
  readonly engine: string;
  readonly available: boolean;
  readonly version?: string | null;
  readonly detail: string;
}

export interface DoctorAdapterStatus {
  readonly name: string;
  readonly available: boolean;
  readonly path: string | null;
  readonly version: string | null;
  readonly status: 'ready' | 'missing';
  readonly installHint: string;
  readonly builtinFallback?: string;
}

export interface RimRuntimeInfo {
  readonly name: 'bun' | 'node';
  readonly version: string;
  readonly platform: NodeJS.Platform;
  readonly arch: string;
  /** 本次审计生效的显式站点画像 (由 runRim 写入报告与基线) */
  readonly profile?: SiteProfile;
}

export interface RimDoctorReport {
  readonly runtime: RimRuntimeInfo;
  readonly lighthouse: {
    readonly available: boolean;
    readonly version: string | null;
    readonly resolvedPath: string | null;
    readonly error?: string;
  };
  readonly axeCore: {
    readonly available: boolean;
    readonly version: string | null;
    readonly resolvedPath: string | null;
    readonly error?: string;
  };
  readonly builtins: {
    readonly tls: DoctorBuiltinCapability;
    readonly load: DoctorBuiltinCapability;
    readonly links: DoctorBuiltinCapability;
    readonly axe: DoctorBuiltinCapability;
  };
  readonly chrome: {
    readonly available: boolean;
    readonly path: string | null;
    readonly version: string | null;
    readonly source: 'option' | 'env' | 'standard' | 'path' | 'none';
    readonly installHint?: string;
  };
  readonly adapters: {
    readonly testssl: DoctorAdapterStatus;
    readonly h2load: DoctorAdapterStatus;
    readonly oha: DoctorAdapterStatus;
    readonly lychee: DoctorAdapterStatus;
    readonly axe: DoctorAdapterStatus;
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

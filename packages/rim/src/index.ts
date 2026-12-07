import {
  type RuleExecutionPlan,
  type RuleSubstageHints,
  extractDeviceFromRuleId,
  inferProbeFromRuleId,
  matchesAnyRule,
  matchesRulePattern,
  normalizeRuleFilters,
  planRuleExecution,
} from './rules.ts';

/**
 * `@iyowei/rim` 可编程 API 公共入口 (`sideEffects: false`, Bun 优先 / Node >= 22.18 回退, 原生双语)。
 */
export {
  type BaselineHostSummary,
  computeBaselineDiff,
  extractBaselineEntry,
  listBaselineHosts,
  loadBaselineHistory,
  parseBaselineJsonl,
  pruneBaselineHistory,
  resolveBaselineCacheRoot,
  resolveGitHeadCommit,
  saveBaselineEntry,
} from './baseline.ts';
export {
  type SafeSpawnInvocation,
  buildSafeSpawnInvocation,
} from './bridge-command.ts';
export {
  AUTO_STATIC_CANDIDATES,
  detectDefaultStaticDir,
  splitSafeCommand,
  startTargetBridge,
} from './bridge.ts';
export {
  type CdpNetworkRecord,
  CdpClient,
  waitForCdpPageWsUrl,
} from './cdp.ts';
export {
  type ChromeDiscoveryResult,
  buildChromeLaunchFlags,
  launchChrome,
  resolveChromePath,
  waitForDevToolsReady,
} from './chrome.ts';
export {
  DEFAULT_CONFIG_FILENAMES,
  DEFAULT_THRESHOLDS,
  SITE_PROFILES,
  SITE_PROFILE_THRESHOLDS,
  type DiscoveredConfigPath,
  type LoadedRimConfig,
  loadRimConfig,
  resolveRimConfigPath,
  validateRimConfig,
} from './config.ts';
export { diagnoseRim, probeWin32ChromeVersion } from './doctor.ts';
export { RimError, type RimErrorCode, isRimError } from './errors.ts';
export {
  type FindingFeedbackContext,
  annotateLighthouseSummariesWithOwner,
  annotateProbeResultsWithFeedback,
  annotateVerdictWithFeedback,
  buildFindingReproCommand,
  classifyFindingOwner,
} from './feedback.ts';
export {
  mergeDeviceThresholds,
  mergeThresholds,
  resolveSiteProfile,
} from './gate-options.ts';
export { runRim } from './gate.ts';
export { renderHtmlReport } from './html-report.ts';
export {
  type HtmlScanResult,
  type PreloadEntry,
  type ScannedLink,
  parseLinkPreloadHeader,
  parseSrcsetUrls,
  resolveHtmlResourceUrl,
  scanHtmlResources,
} from './html-scan.ts';
export { runHttpGate } from './http-gate.ts';
export {
  extractConsoleErrors,
  extractDeprecations,
  extractLcpElement,
  extractTopOpportunities,
} from './lighthouse-diagnostics.ts';
export {
  buildLighthouseConfig,
  extractLighthouseSummary,
  loadLighthouseFn,
  probeLighthousePackage,
  runLighthousePresetAudit,
  toRouteReportSlug,
} from './lighthouse-gate.ts';
export { type RimLocale, pickLocale, sanitizeLine, rimT } from './locale.ts';
export {
  type BorderlineAssessment,
  DEFAULT_NOISE_RETRIES,
  MAX_NOISE_RETRIES,
  assessBorderlinePerfFailure,
  runWithPerfStabilization,
} from './perf-stabilize.ts';
export {
  type H2H3ComparisonResult,
  type ProtocolRunStats,
  runH2H3MtuProbe,
} from './probe-h2h3.ts';
export {
  type BuiltinLoadOutcome,
  probeHttpsAlpn,
  runBuiltinPooledLoad,
} from './probe-load-builtin.ts';
export {
  type LoadLatencyStats,
  MAX_LOAD_CONCURRENCY,
  MAX_LOAD_DURATION_MS,
  MAX_LOAD_REQUESTS,
  computeLatencyPercentiles,
  parseH2loadOutput,
  runLoadProbe,
} from './probe-load.ts';
export { type PerfProbeOutput, runPerfProbe } from './probe-perf.ts';
export {
  type EncodingSample,
  type PreloadAssetMeasure,
  type ProtoProbeOutput,
  QUIC_FIRST_PACKET_BYTES,
  TCP_IW10_FIRST_PACKET_BYTES,
  attachH2H3ToProtoOutput,
  runProtoProbe,
} from './probe-proto.ts';
export {
  type AxeRawPayload,
  loadAxeSource,
  parseAxeRawResult,
  probeAxePackage,
  runAxeOnCdpClient,
  runBuiltinAxeAudit,
} from './probe-quality-axe.ts';
export {
  type LinkCheckRecord,
  type QualityProbeOutput,
  runQualityProbe,
} from './probe-quality.ts';
export {
  appendBuiltinTlsFindings,
  classifyTlsProbeError,
  evaluateTlsAuditResult,
  isWeakTlsCipher,
  isWeakTlsKey,
  runBuiltinTlsAudit,
} from './probe-sec-tls.ts';
export {
  type ParsedCsp,
  auditCspHeader,
  auditSecurityHeaders,
  parseCsp,
  parseCspList,
  runSecProbe,
} from './probe-sec.ts';

export { filterProbeResultsByRules } from './rules-filter.ts';
export {
  type RuleExecutionPlan,
  type RuleSubstageHints,
  extractDeviceFromRuleId,
  inferProbeFromRuleId,
  matchesAnyRule,
  matchesRulePattern,
  normalizeRuleFilters,
  planRuleExecution,
};
export {
  type LocalFetchServer,
  allocateFreePort,
  assertSafeHttpUrl,
  getRuntimeInfo,
  isBunRuntime,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
  resolveSameOriginUrl,
  startFetchServer,
} from './runtime.ts';
export {
  type IpClass,
  LifecycleGuard,
  MAX_DECOMPRESSED_BODY_BYTES,
  MAX_REDIRECT_HOPS,
  MAX_WIRE_BODY_BYTES,
  type PinnedHttpResponse,
  type ResolvedHostPin,
  buildSanitizedChildEnv,
  classifyIpAddress,
  decompressBodySafe,
  escapeHtml,
  isLoopbackIp,
  isLoopbackTarget,
  isPrivateOrReservedIp,
  resolveAndPinHost,
  ssrfHttpRequest,
  toSafeHostSlug,
} from './security.ts';
export { runSmokeGate } from './smoke-gate.ts';
export {
  type StaticSiteServerOptions,
  acceptsEncoding,
  createStaticSiteServer,
  extractPathname,
  normalizeBasePath,
  normalizeStaticPath,
} from './static-server.ts';
export type {
  AuditPreset,
  AxeViolationSummary,
  BaselineDeltaItem,
  BaselineDeviceMetrics,
  BaselineDiffResult,
  BaselineEntry,
  BridgeConfig,
  BridgeType,
  BudgetsConfig,
  BuiltinAxeAuditResult,
  BuiltinTlsAuditResult,
  ChromeSession,
  DeviceMode,
  DoctorAdapterStatus,
  DoctorBuiltinCapability,
  FindingOwner,
  GateCheckItem,
  GateCheckStatus,
  GateKind,
  GateVerdict,
  HttpGateConfig,
  HttpGateResult,
  HttpRouteCheck,
  HttpRouteProbeResult,
  LighthouseBootupItem,
  LighthouseBudgetConfig,
  LighthouseConsoleErrorItem,
  LighthouseDeprecationItem,
  LighthouseFinding,
  LighthouseLcpElementSummary,
  LighthouseLongTask,
  LighthouseMainThreadItem,
  LighthouseMetrics,
  LighthouseOpportunityAuditId,
  LighthouseOpportunityItem,
  LighthousePreset,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
  LighthouseSourceLocation,
  LighthouseThresholds,
  LoadProbeConfig,
  LocalServerConfig,
  ModuleExportKind,
  PerfAdapterInput,
  PerfAdapterOutput,
  PerfDeviceThresholdsConfig,
  PerfProbeConfig,
  PerfRunnerAdapter,
  PerfStabilizationInfo,
  PerfStabilizationSample,
  ProbeFinding,
  ProbeId,
  ProbeResult,
  ProbeStatus,
  ProtoProbeConfig,
  QualityProbeConfig,
  RunRimOptions,
  RunningTarget,
  SecProbeConfig,
  SiteProfile,
  RimConfig,
  RimDeps,
  RimDoctorReport,
  RimProgressEvent,
  RimReport,
  RimRuntimeInfo,
  SmokeFailedRequest,
  SmokeGateConfig,
  SmokeGateResult,
  SmokeStep,
  SmokeStepResult,
  TlsCertSummary,
  TlsProtocolProbeState,
  WaiverRule,
} from './types.ts';
export { type EvaluateVerdictInput, evaluateGateVerdict } from './verdict.ts';
export {
  aggregateProbeStatus,
  applyWaiversToFindings,
  matchWaiver,
} from './waivers.ts';

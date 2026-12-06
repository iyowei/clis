/**
 * `@iyowei/site-gate` 可编程 API 公共入口 (`sideEffects: false`, Bun 优先 / Node >= 22.18 回退, 原生双语)。
 */
export {
  type SafeSpawnInvocation,
  buildSafeSpawnInvocation,
} from './bridge-command.ts';
export {
  detectDefaultStaticDir,
  splitSafeCommand,
  startTargetBridge,
} from './bridge.ts';
export { CdpClient, waitForCdpPageWsUrl } from './cdp.ts';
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
  type DiscoveredConfigPath,
  type LoadedSiteGateConfig,
  loadSiteGateConfig,
  resolveSiteGateConfigPath,
  validateSiteGateConfig,
} from './config.ts';
export { diagnoseSiteGate } from './doctor.ts';
export {
  SiteGateError,
  type SiteGateErrorCode,
  isSiteGateError,
} from './errors.ts';
export { runSiteGate } from './gate.ts';
export { runHttpGate } from './http-gate.ts';
export {
  buildLighthouseConfig,
  extractLighthouseSummary,
  loadLighthouseFn,
  probeLighthousePackage,
  runLighthousePresetAudit,
} from './lighthouse-gate.ts';
export {
  type SiteGateLocale,
  pickLocale,
  sanitizeLine,
  sgT,
} from './locale.ts';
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
  BridgeConfig,
  BridgeType,
  ChromeSession,
  GateCheckItem,
  GateCheckStatus,
  GateKind,
  GateVerdict,
  HttpGateConfig,
  HttpGateResult,
  HttpRouteCheck,
  HttpRouteProbeResult,
  LighthouseBootupItem,
  LighthouseFinding,
  LighthouseLongTask,
  LighthouseMainThreadItem,
  LighthouseMetrics,
  LighthousePreset,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
  LighthouseThresholds,
  ModuleExportKind,
  RunSiteGateOptions,
  RunningTarget,
  SiteGateConfig,
  SiteGateDeps,
  SiteGateDoctorReport,
  SiteGateProgressEvent,
  SiteGateReport,
  SiteGateRuntimeInfo,
  SmokeFailedRequest,
  SmokeGateConfig,
  SmokeGateResult,
  SmokeStep,
  SmokeStepResult,
} from './types.ts';
export { type EvaluateVerdictInput, evaluateGateVerdict } from './verdict.ts';

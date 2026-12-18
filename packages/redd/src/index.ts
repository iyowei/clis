/**
 * `@iyowei/redd` 核心引擎公共导出入口: 供 `@iyowei/redd-cli` 与编程式调用方消费。
 * 统一汇聚模板资产定位、Redis 8 硬件与四层内核推导公式、部署清单校验、SSH 解析、
 * 无敏伴生锁工具、严格模板渲染与 `generateBundle` 编排入口, 保持单一事实来源。
 */
export {
  ASSET_CARRIERS,
  copyTemplateFile,
  readPackageVersion,
  readTemplateFile,
  resolvePackageRoot,
  resolveTemplateFilePath,
  resolveTemplateRoot,
} from './assets.ts';
export {
  type ComputedSizing,
  type ComputeSizingOptions,
  HARDWARE_BOUNDS,
  type KernelTuningSpec,
  computeSizing,
  digitalRoot,
  type FormulaStep,
  type HardwareSpec,
  recommendSafePort,
  SizingError,
  type WorkloadType,
} from './formulas.ts';
export { generateBundle } from './generate.ts';
export { type ReddLocale } from './locale.ts';
export { renderTemplate, TemplateRenderError } from './render.ts';
export {
  deriveRemoteHome,
  parseSshInput,
  resolveServerBackupDir,
  resolveServerStackDir,
} from './ssh.ts';
export {
  assertSafeStateDir,
  assertSafeStateFile,
  deriveCompanionLockPath,
  deriveGlobalOnlyLockPath,
  joinRawUncollapsed,
  randomAlnumSecret,
  randomFingerprint,
  readInstanceLock,
  readManifestFileText,
  removeDirBestEffort,
  withStateLock,
  writeInstanceLock,
  writeSecretFile,
} from './state.ts';
export {
  buildRedisTopSnapshot,
  collectRedisTopSnapshot,
  createRedisTopSampler,
} from './top-collector.ts';
export {
  formatSafeSlowlogCommand,
  parseRedisClientList,
  parseRedisInfo,
  parseRedisPubsubNumsub,
  parseRedisSlowlogText,
  redactRedisSecrets,
} from './top-parser.ts';
export { parseReddProbeOutput } from './top-probe.ts';
export { loadRedisTopTarget } from './top-target.ts';
export {
  type CollectRedisTopOptions,
  type LoadRedisTopTargetOptions,
  type RedisAclUserEntry,
  type RedisClientsMetrics,
  type RedisCommandStatEntry,
  type RedisKeyspaceDbEntry,
  type RedisMemoryMetrics,
  type RedisPersistenceMetrics,
  type RedisPubsubChannelEntry,
  type RedisSlowlogEntry,
  type RedisStatsMetrics,
  type RedisTopDeclaredApp,
  RedisTopError,
  type RedisTopErrorCode,
  type RedisTopRawClient,
  type RedisTopRawCommandStat,
  type RedisTopRawSample,
  type RedisTopSampler,
  type RedisTopSamplerOptions,
  type RedisTopSnapshot,
  type RedisTopTarget,
  type RedisTopTransport,
} from './top-types.ts';
export {
  type AppInput,
  ConfigError,
  type DeployManifest,
  type DeployMode,
  type EphemeralAppCredential,
  type EphemeralCredentialReason,
  type EphemeralCredentials,
  type EphemeralSystemAccount,
  type GenerateOptions,
  type GenerateResult,
  type InstanceLock,
  type K8sTargetSummary,
  type MaxmemoryPolicy,
  type NetworkMode,
  type NodeInput,
  type NodeOs,
  type ParsedSshTarget,
  type PersistenceMode,
  type PodmanTargetSummary,
  type ReddProvisionedApp,
  type RotateMode,
  type TargetSummary,
} from './types.ts';
export {
  ACL_KEY_PREFIX_RE,
  ALNUM_RE,
  APP_NAME_RE,
  DNS_LABEL_RE,
  DNS_SUBDOMAIN_RE,
  IPV4_RE,
  RESERVED_ACL_USERS,
  SAFE_ABS_PATH_RE,
  SAFE_WIN_ABS_PATH_RE,
  validateAppInput,
  validateManifest,
  validateNodeBindIp,
  validateSafeAbsPath,
} from './validate.ts';

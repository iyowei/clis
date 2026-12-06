/**
 * `@iyowei/fan` 可编程 API 唯一公开导出入口。
 * 供 `@iyowei/fan-cli` 与外部自动化脚本调用。
 */
export { createFanController } from './controller.ts';
export {
  DEFAULT_DAEMON_LOG_PATH,
  DEFAULT_DAEMON_SCRIPT_PATH,
  DEFAULT_PLIST_PATH,
  type DaemonPaths,
  FAN_DAEMON_LABEL,
  LEGACY_DAEMON_SCRIPT_PATH,
  MACOS_LAUNCHCTL_BIN,
  buildLaunchDaemonPlist,
  ensurePersistDaemon,
  getPersistDaemonStatus,
  installPersistDaemon,
  uninstallPersistDaemon,
} from './daemon.ts';
export {
  type FanErrorCode,
  type FanErrorDetails,
  type FanErrorOptions,
  FanError,
  isFanError,
} from './errors.ts';
export {
  DEFAULT_DAEMON_SOCKET_PATH,
  IPC_PROTOCOL_VERSION,
  type MacOsDaemonIpcDeps,
  createMacOsDaemonIpc,
  isIpcUnavailableError,
  resolveDaemonSocketPath,
} from './ipc.ts';
export {
  type FanLocale,
  formatFanErrorFromDetails,
  formatSystemErrorDetail,
} from './locale.ts';
export {
  FAN_HELPER_BIN_NAME,
  resolveNativeHelperPath,
} from './native-helper.ts';
export {
  type AppleSmcDeps,
  MACOS_PGREP_BIN,
  MACOS_PYTHON3_BIN,
  MACOS_SUDO_BIN,
  createAppleSmcTransport,
} from './smc-apple.ts';
export { computePercent, parseSpeedSpec, resolveTargetRpm } from './speed.ts';
export {
  DEFAULT_FAN_DIR,
  DEFAULT_FAN_STATE_PATH,
  type MacOsStateStoreDeps,
  createMacOsFanStateStore,
  getEnvSourcedStatePath,
  isEnvSourcedStateStore,
  mergePersistedState,
  readPersistedState,
} from './state.ts';
export {
  AUTO_RELEASE_HYSTERESIS_C,
  type BoostRangeSpec,
  type BoostTempSpec,
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_SPAN_C,
  DEFAULT_BOOST_TEMP_C,
  MAX_BOOST_FULL_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_FULL_TEMP_C,
  MIN_BOOST_SPAN_C,
  MIN_BOOST_TEMP_C,
  TEMP_BOOST_FULL_C,
  computeThermalBoostRpm,
  defaultBoostFullForStart,
  formatTempValue,
  isValidBoostFullTempC,
  isValidBoostTempC,
  normalizeBoostTempC,
  parseBoostFullTempSpec,
  parseBoostRangeSpec,
  parseBoostTempSpec,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal.ts';
export type {
  DaemonSyncReason,
  FanController,
  FanControllerOptions,
  FanDaemonIpc,
  FanDaemonIpcMutateInput,
  FanDaemonIpcMutateResult,
  FanInfo,
  FanMode,
  FanPersistedState,
  FanStateStore,
  FanStatusReport,
  FanTransport,
  FanWarning,
  FanWriteRequest,
  ManualControlStrategy,
  MinFanOptions,
  PersistDaemonAction,
  PersistDaemonStatus,
  PersistDaemonSyncResult,
  PersistedFanEntry,
  SetBoostTempOptions,
  SetSpeedOptions,
  SpeedSpec,
  TargetFanOptions,
} from './types.ts';

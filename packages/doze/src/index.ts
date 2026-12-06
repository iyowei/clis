/**
 * `@iyowei/doze` 可编程 API 唯一公开导出入口。
 * 供 `@iyowei/doze-cli` 与外部自动化脚本调用, 内部模块 `ssh.ts` / `payloads.ts` / `parsers.ts` / `doctor-parsers.ts` / `plan.ts` 严禁经此暴露。
 */
export {
  DEFAULT_DELAY_MS,
  DEFAULT_SSH_TIMEOUT_MS,
  DEFAULT_WAIT_TIMEOUT_MS,
  loadDozeConfig,
  resolveDefaultDozeConfigPath,
  resolveDozeConfigPath,
  resolveTargetFromConfig,
  tryLoadDozeConfig,
  validateDozeConfig,
} from './config.ts';
export {
  removeDozeTarget,
  saveDozeConfig,
  upsertDozeTarget,
} from './config-write.ts';
export { sanitizeLine } from './display.ts';
export { type DiagnoseDozeOptions, diagnoseDoze } from './doctor.ts';
export { dozeTarget } from './doze.ts';
export { type DozeErrorCode, DozeError, isDozeError } from './errors.ts';
export type { DozeLocale } from './locale.ts';
export { probeTcpPort } from './network.ts';
export {
  validateDelayMs,
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
  validateTargetName,
} from './validate.ts';
export type {
  DozeClockDeps,
  DozeConfig,
  DozeDeps,
  DozeDoctorReport,
  DozeMode,
  DozeNetworkDeps,
  DozeOs,
  DozeOsPreference,
  DozePathContext,
  DozeProbeMethod,
  DozeProgressEvent,
  DozeReport,
  DozeSshDeps,
  DozeTargetConfig,
  DozeTargetOptions,
  DozeWarning,
  LoadedDozeConfig,
  RemoteDoctorInspectResult,
  SleepBlocker,
  SshEndpointInfo,
  TcpProbeResult,
} from './types.ts';

/**
 * `@iyowei/fan` 领域错误码与结构化错误类: 供 API 与 `@iyowei/fan-cli` 统一判别分支。
 */
export type FanErrorCode =
  | 'UNSUPPORTED_PLATFORM'
  | 'SMC_UNAVAILABLE'
  | 'SMC_COMMAND_FAILED'
  | 'INVALID_FAN_INDEX'
  | 'INVALID_SPEED'
  | 'INVALID_TEMPERATURE'
  | 'PERMISSION_DENIED'
  | 'STATE_CORRUPT'
  | 'DAEMON_FAILED';

/** 细粒度结构化错误原因码 (供 CLI 双语渲染与脚本精细判别, 向后兼容可缺省) */
export interface FanErrorDetails {
  reason?:
    | 'unsupported_platform'
    | 'missing_helper'
    | 'missing_python'
    | 'smc_service_unavailable'
    | 'smc_timeout'
    | 'smc_command_failed'
    | 'no_fans'
    | 'invalid_fan_index'
    | 'fan_not_found'
    | 'empty_speed'
    | 'relative_speed_unsupported'
    | 'invalid_speed_format'
    | 'invalid_percent'
    | 'invalid_rpm'
    | 'speed_out_of_range'
    | 'invalid_boost_temp'
    | 'boost_temp_out_of_range'
    | 'boost_range_invalid'
    | 'missing_sudo'
    | 'sudo_denied'
    | 'untrusted_env_path'
    | 'ipc_unavailable'
    | 'ipc_untrusted'
    | 'ipc_unauthorized'
    | 'daemon_failed'
    | 'daemon_suspended'
    | 'daemon_sync_failed'
    | 'state_corrupt';
  platform?: string;
  path?: string;
  received?: string;
  minRpm?: number;
  maxRpm?: number;
  minTempC?: number;
  maxTempC?: number;
  startTempC?: number;
  fullTempC?: number;
  minSpanC?: number;
  fanIndex?: number;
  maxIndex?: number;
  timeoutMs?: number;
  elevate?: boolean;
  action?: string;
  detail?: string;
  rollbackStatus?: 'rolled_back' | 'rollback_failed' | 'unpersisted';
}

export interface FanErrorOptions extends ErrorOptions {
  details?: FanErrorDetails;
}

/** 唯一导出的结构化错误类 (携带稳定 `code` 判别字段与可选 `details` 上下文) */
export class FanError extends Error {
  readonly code: FanErrorCode;
  readonly details?: FanErrorDetails;

  constructor(code: FanErrorCode, message: string, options?: FanErrorOptions) {
    super(message, options);
    this.name = 'FanError';
    this.code = code;
    if (options?.details !== undefined) {
      this.details = options.details;
    }
  }
}

/** 兼容同 realm 多副本加载的 `FanError` 类型守卫 (基于 `instanceof Error` 与 `name`/`code` 校验) */
export function isFanError(value: unknown): value is FanError {
  return (
    value instanceof Error &&
    value.name === 'FanError' &&
    typeof (value as { code?: unknown }).code === 'string'
  );
}

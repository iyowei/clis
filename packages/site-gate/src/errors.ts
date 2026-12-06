/**
 * `@iyowei/site-gate` 结构化错误体系 (含稳定机器错误码与可选诊断详情)。
 */

export type SiteGateErrorCode =
  | 'INVALID_ARGUMENT'
  | 'CONFIG_INVALID'
  | 'CONFIG_NOT_FOUND'
  | 'TARGET_UNREACHABLE'
  | 'BRIDGE_FAILED'
  | 'SSRF_BLOCKED'
  | 'CHROME_NOT_FOUND'
  | 'CHROME_LAUNCH_FAILED'
  | 'CDP_ERROR'
  | 'LIGHTHOUSE_UNAVAILABLE'
  | 'LIGHTHOUSE_FAILED'
  | 'SMOKE_FAILED'
  | 'HTTP_GATE_FAILED'
  | 'PROBE_FAILED'
  | 'LOAD_GUARD_ERROR'
  | 'BASELINE_ERROR'
  | 'GATE_FAILED'
  | 'CANCELLED';

export class SiteGateError extends Error {
  public readonly code: SiteGateErrorCode;
  public readonly details?: Readonly<Record<string, unknown>>;

  public constructor(
    code: SiteGateErrorCode,
    message: string,
    details?: Readonly<Record<string, unknown>>,
    cause?: unknown,
  ) {
    super(message, cause !== undefined ? { cause } : undefined);
    this.name = 'SiteGateError';
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

export function isSiteGateError(error: unknown): error is SiteGateError {
  return error instanceof SiteGateError;
}

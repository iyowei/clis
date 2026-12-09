/**
 * `@iyowei/rig` 结构化错误类型与判别原语。
 */

export type RigErrorCode =
  | 'INVALID_ARGUMENT'
  | 'INVALID_CONFIG'
  | 'TARGET_NOT_FOUND'
  | 'UNKNOWN_RULE'
  | 'RUNTIME_UNAVAILABLE'
  | 'INTERNAL_ERROR';

export class RigError extends Error {
  readonly code: RigErrorCode;

  constructor(code: RigErrorCode, message: string) {
    super(message);
    this.name = 'RigError';
    this.code = code;
  }
}

export function isRigError(err: unknown): err is RigError {
  return err instanceof RigError;
}

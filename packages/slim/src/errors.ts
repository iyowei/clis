export type SlimErrorCode =
  | 'INVALID_ARGUMENT'
  | 'NOT_FOUND'
  | 'UNSUPPORTED_FORMAT'
  | 'VERIFY_FAILED'
  | 'IO_ERROR'
  | 'INTERNAL_ERROR';

export class SlimError extends Error {
  readonly code: SlimErrorCode;

  constructor(code: SlimErrorCode, message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = 'SlimError';
    this.code = code;
  }
}

export function isSlimError(error: unknown): error is SlimError {
  return error instanceof SlimError;
}

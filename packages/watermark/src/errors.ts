/**
 * `@iyowei/watermark` 领域错误与原生双语文案原语 (缺省中文, 零外部依赖)。
 * 所有可预期的参数、输入、解码、输出故障统一经 `WatermarkError` 抛出, 携带稳定错误码。
 */
export type WatermarkLocale = 'zh' | 'en';

export type WatermarkErrorCode =
  | 'INVALID_ARGUMENT'
  | 'INPUT_NOT_FOUND'
  | 'INPUT_READ_FAILED'
  | 'INPUT_TOO_LARGE'
  | 'FETCH_FAILED'
  | 'UNSUPPORTED_FORMAT'
  | 'DECODE_FAILED'
  | 'ENCODE_FAILED'
  | 'WRITE_FAILED'
  | 'CANCELLED';

/** 水印流程结构化错误 */
export class WatermarkError extends Error {
  readonly code: WatermarkErrorCode;

  constructor(
    code: WatermarkErrorCode,
    message: string,
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = 'WatermarkError';
    this.code = code;
  }
}

/** 判别未知异常是否为 `WatermarkError` */
export function isWatermarkError(value: unknown): value is WatermarkError {
  return value instanceof WatermarkError;
}

/** 原生双语文案选择 (缺省中文) */
export function loc(
  locale: WatermarkLocale | undefined,
  zh: string,
  en: string,
): string {
  return locale === 'en' ? en : zh;
}

/** 提取未知异常的简短可读消息 */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** 若 `signal` 已中止则立即抛 `WatermarkError('CANCELLED')` */
export function throwIfAborted(
  signal: AbortSignal | undefined,
  locale: WatermarkLocale | undefined,
): void {
  if (signal?.aborted === true) {
    throw new WatermarkError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
}

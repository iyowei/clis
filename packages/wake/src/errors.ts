/**
 * `@iyowei/wake` 领域错误与错误码定义。
 * 所有可预期的配置、校验、网络与中继故障统一经 `WakeError` 抛出。
 */
import { type WakeLocale, loc } from './locale.ts';

export type WakeErrorCode =
  | 'CONFIG_ABSENT'
  | 'CONFIG_READ_FAILED'
  | 'CONFIG_INVALID'
  | 'CONFIG_WRITE_FAILED'
  | 'TARGET_NOT_FOUND'
  | 'INVALID_TARGET'
  | 'INVALID_MAC'
  | 'INVALID_HOST'
  | 'INVALID_PORT'
  | 'INVALID_BROADCAST'
  | 'INVALID_RELAY'
  | 'NETWORK_FAILED'
  | 'RELAY_FAILED'
  | 'CANCELLED';

/** 唤醒流程结构化错误 */
export class WakeError extends Error {
  readonly code: WakeErrorCode;

  constructor(code: WakeErrorCode, message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = 'WakeError';
    this.code = code;
  }
}

/** 判别未知异常是否为 `WakeError` */
export function isWakeError(value: unknown): value is WakeError {
  return value instanceof WakeError;
}

/** 若 `signal` 已中止则立即抛 `WakeError('CANCELLED')` */
export function throwIfAborted(
  signal?: AbortSignal,
  locale?: WakeLocale,
): void {
  if (signal?.aborted === true) {
    throw new WakeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
}

/** 将异步操作与 `AbortSignal` 竞速, 中止时立即拒绝为 `WakeError('CANCELLED')` */
export async function raceWithAbort<T>(
  promise: Promise<T>,
  signal?: AbortSignal,
  locale?: WakeLocale,
): Promise<T> {
  throwIfAborted(signal, locale);
  if (signal === undefined) return await promise;
  return await new Promise<T>((resolve, reject) => {
    const onAbort = (): void =>
      reject(
        new WakeError(
          'CANCELLED',
          loc(locale, '操作已取消', 'Operation cancelled'),
        ),
      );
    signal.addEventListener('abort', onAbort, { once: true });
    void promise
      .then(
        (value) => {
          signal.removeEventListener('abort', onAbort);
          resolve(value);
        },
        (error: unknown) => {
          signal.removeEventListener('abort', onAbort);
          reject(error instanceof Error ? error : new Error(String(error)));
        },
      )
      .catch(() => {});
  });
}

/** 支持取消的等待延迟: 默认走可清除的 `setTimeout`, 注入自定义 `sleep` 时经 `raceWithAbort` 中断 */
export async function sleepCancelable(
  customSleep: ((ms: number) => Promise<void>) | undefined,
  ms: number,
  signal?: AbortSignal,
  locale?: WakeLocale,
): Promise<void> {
  throwIfAborted(signal, locale);
  if (customSleep !== undefined) {
    await raceWithAbort(customSleep(ms), signal, locale);
    return;
  }
  if (signal === undefined) {
    await new Promise<void>((resolve) => setTimeout(resolve, ms));
    return;
  }
  await new Promise<void>((resolve, reject) => {
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(
        new WakeError(
          'CANCELLED',
          loc(locale, '操作已取消', 'Operation cancelled'),
        ),
      );
    };
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    signal.addEventListener('abort', onAbort, { once: true });
  });
}

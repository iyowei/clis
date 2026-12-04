/**
 * `@iyowei/fan` 环境变量来源状态路径 (`FAN_STATE_PATH`) 登记与特权写入前 fail-closed 守卫。
 */
import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import type { FanStateStore } from './types.ts';

export const DEFAULT_FAN_DIR = '/Library/Application Support/iyowei-fan';
export const DEFAULT_FAN_STATE_PATH = `${DEFAULT_FAN_DIR}/state.json`;

const ENV_SOURCED_STATE_PATHS = new WeakMap<FanStateStore, string>();
const ENV_WRITE_PRECHECKS = new WeakMap<FanStateStore, () => void>();

export function stateCorruptErr(
  statePath: string,
  detail: string,
  zh: string,
  en: string,
  locale?: FanLocale,
  cause?: unknown,
): FanError {
  return new FanError('STATE_CORRUPT', loc(locale, zh, en), {
    ...(cause !== undefined ? { cause } : {}),
    details: { reason: 'state_corrupt', path: statePath, detail },
  });
}

export function statePermErr(
  statePath: string,
  code: string,
  zh: string,
  en: string,
  locale?: FanLocale,
  cause?: unknown,
): FanError {
  return new FanError('PERMISSION_DENIED', loc(locale, zh, en), {
    ...(cause !== undefined ? { cause } : {}),
    details: { path: statePath, detail: code },
  });
}

/** 构造不可信环境变量覆写特权路径错误 (`PERMISSION_DENIED` / `untrusted_env_path`) */
export function untrustedEnvWriteError(
  statePath: string,
  locale?: FanLocale,
): FanError {
  return new FanError(
    'PERMISSION_DENIED',
    loc(
      locale,
      `特权写入路径禁止通过环境变量 FAN_STATE_PATH 覆写 (${statePath})`,
      `Refused untrusted FAN_STATE_PATH environment override in privileged write (${statePath})`,
    ),
    { details: { reason: 'untrusted_env_path', path: statePath } },
  );
}

/** 登记环境变量来源的状态存储及其离线写前校验器 */
export function registerEnvSourcedStateStore(
  store: FanStateStore,
  statePath: string,
  precheck?: () => void,
): void {
  ENV_SOURCED_STATE_PATHS.set(store, statePath);
  if (precheck !== undefined) ENV_WRITE_PRECHECKS.set(store, precheck);
}

/** 返回环境变量来源状态存储的原始 `FAN_STATE_PATH` 值 (非环境变量来源返回 `undefined`) */
export const getEnvSourcedStatePath = (
  store: FanStateStore,
): string | undefined => ENV_SOURCED_STATE_PATHS.get(store);

/** 判断状态存储是否源自 `FAN_STATE_PATH` 环境变量 */
export const isEnvSourcedStateStore = (store: FanStateStore): boolean =>
  ENV_SOURCED_STATE_PATHS.has(store);

/** 在守护 IPC 或硬件写入前 fail-closed 校验不可信 `FAN_STATE_PATH` 覆写 */
export function assertEnvStateStoreTrusted(
  store: FanStateStore | undefined,
  opts: { viaDaemonIpc: boolean; locale?: FanLocale },
): void {
  if (store === undefined) return;
  const envPath = ENV_SOURCED_STATE_PATHS.get(store);
  if (envPath === undefined || envPath === DEFAULT_FAN_STATE_PATH) return;
  if (opts.viaDaemonIpc) throw untrustedEnvWriteError(envPath, opts.locale);
  ENV_WRITE_PRECHECKS.get(store)?.();
}

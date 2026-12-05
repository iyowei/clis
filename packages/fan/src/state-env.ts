/**
 * `@iyowei/fan` 环境变量来源状态路径 (`FAN_STATE_PATH`) 登记与特权写入前 fail-closed 守卫。
 */
import { randomBytes } from 'node:crypto';
import { lstatSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import type { FanStateStore, PersistedFanEntry } from './types.ts';

export const DEFAULT_FAN_DIR = '/Library/Application Support/iyowei-fan';
export const DEFAULT_FAN_STATE_PATH = `${DEFAULT_FAN_DIR}/state.json`;
export const MAX_STATE_FILE_BYTES = 65_536;

export function isValidPersistedEntry(
  value: unknown,
): value is PersistedFanEntry {
  if (value === null || typeof value !== 'object') return false;
  const record = value as Record<string, unknown>;
  if (record.mode === 'auto') return true;
  if (record.mode !== 'manual') return false;
  if (
    record.strategy !== undefined &&
    record.strategy !== 'floor' &&
    record.strategy !== 'fixed'
  ) {
    return false;
  }
  const kind = record.kind;
  const num = record.value;
  if (typeof num !== 'number' || !Number.isFinite(num)) return false;
  if (kind === 'percent') return num >= 0 && num <= 100;
  if (kind === 'rpm') return num > 0 && num <= 100_000;
  return false;
}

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

/** 拦截空路径、尾斜杠与尾 `.`/`..` 目录段, 防 POSIX 下 `nonexistent/..` 绕过非普通文件校验或建出垃圾目录 */
export function assertValidStatePathForm(
  statePath: string,
  locale?: FanLocale,
): void {
  const trimmed = statePath.trim();
  if (
    trimmed === '' ||
    /[\\/]$/.test(trimmed) ||
    /(?:^|[\\/])\.\.?$/.test(trimmed)
  ) {
    throw stateCorruptErr(
      statePath,
      'invalid path',
      `持久化状态路径必须为普通文件路径: ${statePath}`,
      `Persisted state path must be a regular file path: ${statePath}`,
      locale,
    );
  }
}

/** 校验归一化后的状态目标叶节点若存在则必为普通文件 (拦截 FIFO/目录/软链被 rename 替换销毁) */
export function assertRegularStateLeafIfExists(
  resolvedPath: string,
  locale?: FanLocale,
): void {
  try {
    const st = lstatSync(resolvedPath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw stateCorruptErr(
        resolvedPath,
        'non-regular file',
        `持久化状态路径必须为普通文件: ${resolvedPath}`,
        `Persisted state path must be a regular file: ${resolvedPath}`,
        locale,
      );
    }
  } catch (error) {
    if (error instanceof FanError) throw error;
    const code = (error as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') return;
    if (code === 'EACCES' || code === 'EPERM') {
      throw statePermErr(
        resolvedPath,
        code,
        `无权检查持久化状态路径: ${resolvedPath}`,
        `Permission denied inspecting persisted state path: ${resolvedPath}`,
        locale,
        error,
      );
    }
    throw error;
  }
}

/** 探查当前有效 UID 是否对目标状态路径所在最近已存在父目录具备直接写权限 */
export function canWriteDirectly(
  statePath: string,
  geteuid: () => number,
  existsFn: (path: string) => boolean,
): boolean {
  if (geteuid() === 0) return true;
  let probeDir: string | null = dirname(statePath);
  while (probeDir !== null && !existsFn(probeDir)) {
    const up = dirname(probeDir);
    probeDir = up === probeDir ? null : up;
  }
  if (probeDir === null) return false;
  const probe = join(
    probeDir,
    `.write-probe-${String(process.pid)}-${randomBytes(6).toString('hex')}`,
  );
  let created = false;
  try {
    writeFileSync(probe, '', { flag: 'wx', mode: 0o600 });
    created = true;
    renameSync(probe, probe);
    return true;
  } catch {
    return false;
  } finally {
    if (created) {
      try {
        rmSync(probe, { force: true });
      } catch {
        // 忽略探针清理权限错, 严禁覆盖 return false 阻断 sudo fan-helper 提权回退
      }
    }
  }
}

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

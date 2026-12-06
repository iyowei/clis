/**
 * `@iyowei/fan` 本地守护 Unix Domain Socket IPC 同步客户端:
 * - 免 `sudo` 经原生 Universal Mach-O 助手 (`fan-helper ipc-client`) 向常驻 root `LaunchDaemon` (`com.iyowei.fan`)
 *   发送受白名单约束的调速与持久化指令;
 * - 生产模式下强制双向校验 (客户端验父目录与套接字非软链、确为 `S_ISSOCK`、归属 `root`、非全局可写,
 *   并在连接后经 `getpeereid` 复核对端确为 `uid=0`), 安全校验失败一律 fail-closed 抛 `PERMISSION_DENIED`, 绝不静默降级。
 */
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { isAbsolute } from 'node:path';

import {
  FanError,
  type FanErrorCode,
  type FanErrorDetails,
  isFanError,
} from './errors.ts';
import { type FanLocale, formatFanErrorFromDetails, loc } from './locale.ts';
import { resolveNativeHelperPath } from './native-helper.ts';
import { DEFAULT_FAN_DIR } from './state.ts';
import type {
  FanDaemonIpc,
  FanDaemonIpcMutateInput,
  FanDaemonIpcMutateResult,
  FanInfo,
  FanPersistedState,
} from './types.ts';

export const DEFAULT_DAEMON_SOCKET_PATH = `${DEFAULT_FAN_DIR}/fan.sock`;
export const IPC_PROTOCOL_VERSION = 1;

const VALID_ERROR_CODES: ReadonlySet<string> = new Set<FanErrorCode>([
  'UNSUPPORTED_PLATFORM',
  'SMC_UNAVAILABLE',
  'SMC_COMMAND_FAILED',
  'INVALID_FAN_INDEX',
  'INVALID_SPEED',
  'INVALID_TEMPERATURE',
  'PERMISSION_DENIED',
  'STATE_CORRUPT',
  'DAEMON_FAILED',
]);

export interface MacOsDaemonIpcDeps {
  socketPath?: string;
  platform?: NodeJS.Platform;
  /** 原生 `fan-helper` 绝对路径覆写 */
  helperBin?: string;
  /** @deprecated 不再使用, 保留可选字段以兼容旧调用方 */
  python3Bin?: string;
  env?: Record<string, string | undefined>;
  exists?: (path: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
  /** 强制要求父目录、套接字与对端进程均归属 root (默认 true; 仅测试沙箱可显式传 false, 严禁由环境变量放开) */
  requireRootSocket?: boolean;
  pingTimeoutMs?: number;
  mutateTimeoutMs?: number;
  sleepSync?: (ms: number) => void;
  locale?: FanLocale;
}

/** 解析本地守护 IPC 套接字路径 (优先显式入参 -> `FAN_SOCKET_PATH` -> 默认 `/Library/Application Support/iyowei-fan/fan.sock`) */
export function resolveDaemonSocketPath(
  socketPath?: string,
  env: Record<string, string | undefined> = process.env,
): string {
  if (socketPath !== undefined && socketPath.trim() !== '') {
    return socketPath.trim();
  }
  const fromEnv = env.FAN_SOCKET_PATH?.trim();
  return fromEnv !== undefined && fromEnv !== ''
    ? fromEnv
    : DEFAULT_DAEMON_SOCKET_PATH;
}

const SLEEP_BUFFER = new Int32Array(new SharedArrayBuffer(4));

function defaultSleepSync(ms: number): void {
  if (ms <= 0) return;
  Atomics.wait(SLEEP_BUFFER, 0, 0, ms);
}

function toFanErrorCode(raw: unknown): FanErrorCode {
  return typeof raw === 'string' && VALID_ERROR_CODES.has(raw)
    ? (raw as FanErrorCode)
    : 'DAEMON_FAILED';
}

function buildErrorDetails(obj: Record<string, unknown>): FanErrorDetails {
  const details: FanErrorDetails = {};
  if (typeof obj.reason === 'string') {
    details.reason = obj.reason as FanErrorDetails['reason'];
  }
  if (typeof obj.path === 'string') details.path = obj.path;
  if (typeof obj.detail === 'string') details.detail = obj.detail;
  if (typeof obj.received === 'string') details.received = obj.received;
  if (typeof obj.minRpm === 'number') details.minRpm = obj.minRpm;
  if (typeof obj.maxRpm === 'number') details.maxRpm = obj.maxRpm;
  if (typeof obj.minTempC === 'number') details.minTempC = obj.minTempC;
  if (typeof obj.maxTempC === 'number') details.maxTempC = obj.maxTempC;
  if (typeof obj.startTempC === 'number') details.startTempC = obj.startTempC;
  if (typeof obj.fullTempC === 'number') details.fullTempC = obj.fullTempC;
  if (typeof obj.minSpanC === 'number') details.minSpanC = obj.minSpanC;
  if (typeof obj.fanIndex === 'number') details.fanIndex = obj.fanIndex;
  if (typeof obj.maxIndex === 'number') details.maxIndex = obj.maxIndex;
  return details;
}

function parseRawIpcResponse(
  stdout: string,
  socketPath: string,
  locale?: FanLocale,
): Record<string, unknown> {
  const trimmed = stdout.trim();
  if (trimmed === '') {
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        locale,
        `守护 IPC 返回为空: ${socketPath}`,
        `Daemon IPC returned empty response: ${socketPath}`,
      ),
      {
        details: {
          reason: 'ipc_unavailable',
          path: socketPath,
          detail: 'empty IPC response',
        },
      },
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(trimmed);
  } catch (error) {
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        locale,
        `守护 IPC 返回非法 JSON: ${socketPath}`,
        `Daemon IPC returned invalid JSON: ${socketPath}`,
      ),
      {
        cause: error,
        details: {
          reason: 'daemon_failed',
          path: socketPath,
          detail: 'invalid IPC JSON response',
        },
      },
    );
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        locale,
        `守护 IPC 返回格式异常: ${socketPath}`,
        `Daemon IPC returned unexpected response shape: ${socketPath}`,
      ),
      {
        details: {
          reason: 'daemon_failed',
          path: socketPath,
          detail: 'unexpected IPC response shape',
        },
      },
    );
  }
  return parsed as Record<string, unknown>;
}

function resolveIpcErrorMessage(
  code: FanErrorCode,
  details: FanErrorDetails,
  rawMessage: unknown,
  locale: FanLocale | undefined,
): string {
  if (locale !== 'en') {
    return typeof rawMessage === 'string' && rawMessage !== ''
      ? rawMessage
      : `守护 IPC 请求被拒绝 (${code})`;
  }
  const fromDetails = formatFanErrorFromDetails(details, 'en');
  if (fromDetails !== undefined) return fromDetails;
  if (
    typeof rawMessage === 'string' &&
    rawMessage !== '' &&
    !/[\u4e00-\u9fff]/.test(rawMessage)
  ) {
    return rawMessage;
  }
  return `Daemon IPC request rejected (${code})`;
}

/** 判别错误是否为可安全回退直连 sudo 的「IPC 通道未就绪」状态 (绝不含安全拒绝或硬件/配置错误) */
export function isIpcUnavailableError(error: unknown): boolean {
  return (
    isFanError(error) &&
    error.code === 'DAEMON_FAILED' &&
    error.details?.reason === 'ipc_unavailable'
  );
}

function parseMutateResponse(
  obj: Record<string, unknown>,
  socketPath: string,
  locale?: FanLocale,
): FanDaemonIpcMutateResult {
  if (!Array.isArray(obj.fans)) {
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        locale,
        '守护 IPC 响应缺少 fans 列表',
        'Daemon IPC response is missing fans array',
      ),
      {
        details: {
          reason: 'daemon_failed',
          path: socketPath,
          detail: 'missing fans array in IPC response',
        },
      },
    );
  }
  const temp =
    typeof obj.hotspotTempC === 'number' &&
    Number.isFinite(obj.hotspotTempC) &&
    obj.hotspotTempC > 0 &&
    obj.hotspotTempC <= 125
      ? obj.hotspotTempC
      : undefined;
  const persisted =
    obj.persisted !== undefined &&
    obj.persisted !== null &&
    typeof obj.persisted === 'object'
      ? (obj.persisted as FanPersistedState)
      : undefined;
  return {
    fans: obj.fans as FanInfo[],
    ...(temp !== undefined ? { hotspotTempC: temp } : {}),
    ...(persisted !== undefined ? { persisted } : {}),
    didPersist: obj.didPersist === true,
  };
}

/** 创建基于受控 Unix Domain Socket 的本地守护同步 IPC 客户端 */
export function createMacOsDaemonIpc(
  deps: MacOsDaemonIpcDeps = {},
): FanDaemonIpc {
  const env = deps.env ?? process.env;
  const socketPath = resolveDaemonSocketPath(deps.socketPath, env);
  const platform = deps.platform ?? process.platform;
  const helperBin = deps.helperBin ?? resolveNativeHelperPath();
  const existsFn = deps.exists ?? existsSync;
  const spawnSyncFn = deps.spawnSyncFn ?? spawnSync;
  const requireRootSocket = deps.requireRootSocket ?? true;
  const pingTimeoutMs = deps.pingTimeoutMs ?? 1_500;
  const mutateTimeoutMs = deps.mutateTimeoutMs ?? 20_000;
  const sleepSync = deps.sleepSync ?? defaultSleepSync;
  const locale = deps.locale;

  function sendRaw(
    payload: Record<string, unknown>,
    timeoutMs: number,
  ): Record<string, unknown> {
    if (platform !== 'darwin') {
      throw new FanError(
        'DAEMON_FAILED',
        loc(
          locale,
          `当前平台不支持本地 Unix Socket IPC (${platform})`,
          `Local Unix Socket IPC is not supported on this platform (${platform})`,
        ),
        {
          details: {
            reason: 'ipc_unavailable',
            path: socketPath,
            detail: `unsupported platform ${platform}`,
          },
        },
      );
    }
    const isPathSpec =
      isAbsolute(helperBin) ||
      helperBin.includes('/') ||
      helperBin.includes('\\');
    if ((deps.exists !== undefined || isPathSpec) && !existsFn(helperBin)) {
      throw new FanError(
        'DAEMON_FAILED',
        loc(
          locale,
          `缺少原生 AppleSMC 助手 (${helperBin})`,
          `Native AppleSMC helper binary is missing (${helperBin})`,
        ),
        {
          details: {
            reason: 'ipc_unavailable',
            path: helperBin,
            detail: 'missing fan-helper',
          },
        },
      );
    }

    const res = spawnSyncFn(
      helperBin,
      [
        'ipc-client',
        socketPath,
        JSON.stringify(payload),
        String(timeoutMs),
        requireRootSocket ? '1' : '0',
      ],
      {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: timeoutMs + 2_000,
      },
    );

    if (res.error !== undefined) {
      throw new FanError(
        'DAEMON_FAILED',
        loc(
          locale,
          `调用守护 IPC 客户端失败: ${res.error.message}`,
          `Failed to invoke daemon IPC client: ${res.error.message}`,
        ),
        {
          cause: res.error,
          details: {
            reason: 'ipc_unavailable',
            path: socketPath,
            detail: res.error.message,
          },
        },
      );
    }
    if (res.status !== 0) {
      const stderr = (res.stderr ?? '').trim();
      throw new FanError(
        'DAEMON_FAILED',
        loc(
          locale,
          stderr !== ''
            ? `守护 IPC 客户端异常退出: ${stderr}`
            : `守护 IPC 客户端异常退出 (${String(res.status)})`,
          stderr !== ''
            ? `Daemon IPC client exited abnormally: ${stderr}`
            : `Daemon IPC client exited abnormally (exit code ${String(res.status)})`,
        ),
        {
          details: {
            reason: 'daemon_failed',
            path: socketPath,
            detail: stderr || `exit code ${String(res.status)}`,
          },
        },
      );
    }

    const obj = parseRawIpcResponse(res.stdout ?? '', socketPath, locale);
    if (obj.ok !== true) {
      const code = toFanErrorCode(obj.code);
      const details = buildErrorDetails(obj);
      const message = resolveIpcErrorMessage(
        code,
        details,
        obj.message,
        locale,
      );
      throw new FanError(code, message, { details });
    }
    return obj;
  }

  function ping(): boolean {
    try {
      const res = sendRaw(
        { v: IPC_PROTOCOL_VERSION, op: 'ping' },
        pingTimeoutMs,
      );
      return res.v === IPC_PROTOCOL_VERSION;
    } catch {
      return false;
    }
  }

  function waitReady(timeoutMs = 3_000): boolean {
    const deadline = Date.now() + Math.max(0, timeoutMs);
    for (;;) {
      if (ping()) return true;
      const remaining = deadline - Date.now();
      if (remaining <= 0) return false;
      sleepSync(Math.min(50, remaining));
    }
  }

  function mutate(input: FanDaemonIpcMutateInput): FanDaemonIpcMutateResult {
    const hasUpdates =
      input.persist &&
      input.updates !== undefined &&
      Object.keys(input.updates).length > 0;
    const payload: Record<string, unknown> = {
      v: IPC_PROTOCOL_VERSION,
      op: 'mutate',
      requests: input.requests,
      persist: input.persist,
      ...(hasUpdates ? { updates: input.updates } : {}),
      ...(input.persist && input.boostTempC !== undefined
        ? { boostTempC: input.boostTempC }
        : {}),
      ...(input.persist && input.boostFullTempC !== undefined
        ? { boostFullTempC: input.boostFullTempC }
        : {}),
      ...(!input.persist && input.reattach === true ? { reattach: true } : {}),
    };
    const obj = sendRaw(payload, mutateTimeoutMs);
    return parseMutateResponse(obj, socketPath, locale);
  }

  return {
    socketPath,
    ping,
    waitReady,
    mutate,
  };
}

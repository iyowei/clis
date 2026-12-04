/**
 * 持久化预设状态读写 (`state.json` v1):
 * 支持安全无符号链接写盘、跨风扇条目合并, 并在非 root 用户调用时通过 `/usr/bin/sudo <fan-helper> write-state`
 * 以 `0755`/`0644` 权限写入系统目录, 使普通用户与开机 `LaunchDaemon` 共享同一份状态源。
 */
import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  existsSync,
  fsyncSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';

import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import {
  assertNoSymlinkPath,
  resolveNativeHelperPath,
} from './native-helper.ts';
import { MACOS_SUDO_BIN } from './smc-apple.ts';
import type {
  FanPersistedState,
  FanStateStore,
  PersistedFanEntry,
} from './types.ts';

export const DEFAULT_FAN_DIR = '/Library/Application Support/iyowei-fan';
export const DEFAULT_FAN_STATE_PATH = `${DEFAULT_FAN_DIR}/state.json`;

function isValidEntry(value: unknown): value is PersistedFanEntry {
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

const MAX_STATE_FILE_BYTES = 65_536;

function stateCorruptErr(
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

function statePermErr(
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

/** 从磁盘读取并校验 `state.json` v1; 不存在返回 `null`, 损坏或遇符号链接/非普通文件抛 `STATE_CORRUPT` */
export function readPersistedState(
  statePath: string,
  locale?: FanLocale,
): FanPersistedState | null {
  let st;
  try {
    assertNoSymlinkPath(statePath, locale);
    st = lstatSync(statePath);
  } catch (error) {
    if (error instanceof FanError) throw error;
    const code = (error as NodeJS.ErrnoException).code;
    if (code === 'ENOENT') return null;
    if (code === 'EACCES' || code === 'EPERM') {
      throw statePermErr(
        statePath,
        code,
        `无权读取持久化状态文件: ${statePath}`,
        `Permission denied reading persisted state file: ${statePath}`,
        locale,
        error,
      );
    }
    throw error;
  }
  if (!st.isFile()) {
    throw stateCorruptErr(
      statePath,
      'non-regular file',
      `持久化状态路径必须为普通文件: ${statePath}`,
      `Persisted state path must be a regular file: ${statePath}`,
      locale,
    );
  }
  if (st.size > MAX_STATE_FILE_BYTES) {
    throw stateCorruptErr(
      statePath,
      'file too large',
      `持久化状态文件体积超出上限 (${String(MAX_STATE_FILE_BYTES)} 字节): ${statePath}`,
      `Persisted state file exceeds size limit (${String(MAX_STATE_FILE_BYTES)} bytes): ${statePath}`,
      locale,
    );
  }
  let rawText: string;
  try {
    rawText = readFileSync(statePath, 'utf8');
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code === 'EACCES' || code === 'EPERM') {
      throw statePermErr(
        statePath,
        code,
        `无权读取持久化状态文件: ${statePath}`,
        `Permission denied reading persisted state file: ${statePath}`,
        locale,
        error,
      );
    }
    throw stateCorruptErr(
      statePath,
      code ?? 'read failed',
      `读取持久化状态文件失败: ${statePath}`,
      `Failed to read persisted state file: ${statePath}`,
      locale,
      error,
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (error) {
    throw stateCorruptErr(
      statePath,
      'invalid JSON',
      `持久化状态文件损坏 (非合法 JSON): ${statePath}`,
      `Persisted state file is corrupted (invalid JSON): ${statePath}`,
      locale,
      error,
    );
  }
  if (parsed === null || typeof parsed !== 'object') {
    throw stateCorruptErr(
      statePath,
      'expected object',
      `持久化状态格式异常: ${statePath}`,
      `Persisted state file format is invalid: ${statePath}`,
      locale,
    );
  }
  const obj = parsed as Record<string, unknown>;
  if (
    obj.version !== 1 ||
    obj.fans === null ||
    typeof obj.fans !== 'object' ||
    Array.isArray(obj.fans)
  ) {
    throw stateCorruptErr(
      statePath,
      'unsupported schema',
      `持久化状态版本或字段不合法: ${statePath}`,
      `Persisted state file schema or fields are invalid: ${statePath}`,
      locale,
    );
  }
  const cleanFans: Record<string, PersistedFanEntry> = Object.create(
    null,
  ) as Record<string, PersistedFanEntry>;
  for (const [k, v] of Object.entries(obj.fans as Record<string, unknown>)) {
    if (!/^(?:0|[1-9]\d*)$/.test(k) || !isValidEntry(v)) {
      throw new FanError(
        'STATE_CORRUPT',
        loc(
          locale,
          `持久化状态中风扇 ${k} 条目不合法: ${statePath}`,
          `Persisted state file has invalid entry for fan ${k}: ${statePath}`,
        ),
        {
          details: {
            reason: 'state_corrupt',
            path: statePath,
            detail: `invalid fan entry '${k}'`,
          },
        },
      );
    }
    cleanFans[k] = v;
  }
  return {
    version: 1,
    updatedAt: typeof obj.updatedAt === 'string' ? obj.updatedAt : '',
    fans: { ...cleanFans },
  };
}

/** 纯函数合并单次变更到现有持久化状态 */
export function mergePersistedState(
  existing: FanPersistedState | null,
  updates: Readonly<Record<string, PersistedFanEntry>>,
  updatedAt = new Date().toISOString(),
): FanPersistedState {
  const nextFans: Record<string, PersistedFanEntry> = {
    ...existing?.fans,
  };
  for (const [k, v] of Object.entries(updates)) {
    nextFans[k] = v;
  }
  return {
    version: 1,
    updatedAt,
    fans: nextFans,
  };
}

function nearestExistingAncestor(
  targetDir: string,
  existsFn: (path: string) => boolean,
): string | null {
  let cur = targetDir;
  while (!existsFn(cur)) {
    const up = dirname(cur);
    if (up === cur) return null;
    cur = up;
  }
  return cur;
}

function canWriteDirectly(
  statePath: string,
  geteuid: () => number,
  existsFn: (path: string) => boolean,
): boolean {
  if (geteuid() === 0) return true;
  const probeDir = nearestExistingAncestor(dirname(statePath), existsFn);
  if (probeDir === null) return false;
  const probe = join(
    probeDir,
    `.write-probe-${String(process.pid)}-${randomBytes(6).toString('hex')}`,
  );
  try {
    writeFileSync(probe, '', { flag: 'wx', mode: 0o600 });
    renameSync(probe, probe);
    return true;
  } catch {
    return false;
  } finally {
    rmSync(probe, { force: true });
  }
}

export interface MacOsStateStoreDeps {
  statePath?: string;
  platform?: NodeJS.Platform;
  /** 原生 `fan-helper` 绝对路径覆写 */
  helperBin?: string;
  /** @deprecated 不再使用, 保留可选字段以兼容旧调用方 */
  python3Bin?: string;
  sudoBin?: string;
  env?: Record<string, string | undefined>;
  geteuid?: () => number;
  exists?: (path: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
  writeTimeoutMs?: number;
  /** 非交互模式 (如 `--json`): 向 `/usr/bin/sudo` 传入 `-n` 并启用超时, 禁止打开 `/dev/tty` 阻塞 */
  nonInteractive?: boolean;
  locale?: FanLocale;
}

const ENV_SOURCED_STATE_STORES = new WeakSet<FanStateStore>();
/** 判断状态存储是否源自 `FAN_STATE_PATH` 环境变量 */
export const isEnvSourcedStateStore = (store: FanStateStore): boolean =>
  ENV_SOURCED_STATE_STORES.has(store);

/** 创建默认 macOS 状态存储 (读免提权; 写目录受 root 保护时自动经 `/usr/bin/sudo` 调用原生助手原子落盘) */
export function createMacOsFanStateStore(
  deps: MacOsStateStoreDeps = {},
): FanStateStore {
  const env = deps.env ?? process.env;
  const rawEnvPath = env.FAN_STATE_PATH?.trim();
  const statePathFromEnv =
    deps.statePath === undefined &&
    rawEnvPath !== undefined &&
    rawEnvPath !== '';
  const statePath =
    deps.statePath ??
    (rawEnvPath !== undefined && rawEnvPath !== ''
      ? rawEnvPath
      : DEFAULT_FAN_STATE_PATH);
  const platform = deps.platform ?? process.platform;
  const helperBin = deps.helperBin ?? resolveNativeHelperPath();
  const sudoBin = deps.sudoBin ?? MACOS_SUDO_BIN;
  const geteuid =
    deps.geteuid ??
    (() => (typeof process.geteuid === 'function' ? process.geteuid() : -1));
  const existsFn = deps.exists ?? existsSync;
  const spawnSyncFn = deps.spawnSyncFn ?? spawnSync;
  const writeTimeoutMs = deps.writeTimeoutMs ?? 30_000;
  const nonInteractive = deps.nonInteractive === true;
  const locale = deps.locale;

  const store: FanStateStore = {
    path: statePath,
    read(): FanPersistedState | null {
      return readPersistedState(statePath, locale);
    },
    write(state: FanPersistedState): void {
      const serialized = `${JSON.stringify(state, null, 2)}\n`;
      const isRoot = geteuid() === 0;
      const untrustedEnvOverride =
        statePathFromEnv && statePath !== DEFAULT_FAN_STATE_PATH;
      if (untrustedEnvOverride && isRoot) {
        throw new FanError(
          'PERMISSION_DENIED',
          loc(
            locale,
            `特权写入路径禁止通过环境变量 FAN_STATE_PATH 覆写 (${statePath})`,
            `Refused untrusted FAN_STATE_PATH environment override in privileged write (${statePath})`,
          ),
          { details: { reason: 'untrusted_env_path', path: statePath } },
        );
      }
      try {
        assertNoSymlinkPath(statePath, locale);
      } catch (error) {
        const code = (error as NodeJS.ErrnoException).code;
        if (code === 'EACCES' || code === 'EPERM') {
          if (isRoot || untrustedEnvOverride || platform !== 'darwin') {
            throw new FanError(
              'PERMISSION_DENIED',
              loc(
                locale,
                `无权检查持久化状态路径: ${statePath}`,
                `Permission denied inspecting persisted state path: ${statePath}`,
              ),
              { cause: error, details: { path: statePath, detail: code } },
            );
          }
          // 非 root 无法遍历 root 0700 父目录时, 交由后续 sudo fan-helper 以 root 身份执行 ensure_dir_secure 校验
        } else {
          throw error;
        }
      }
      const directWritable = canWriteDirectly(statePath, geteuid, existsFn);
      if (untrustedEnvOverride && !directWritable && platform === 'darwin') {
        throw new FanError(
          'PERMISSION_DENIED',
          loc(
            locale,
            `特权写入路径禁止通过环境变量 FAN_STATE_PATH 覆写 (${statePath})`,
            `Refused untrusted FAN_STATE_PATH environment override in privileged write (${statePath})`,
          ),
          { details: { reason: 'untrusted_env_path', path: statePath } },
        );
      }
      if (directWritable || platform !== 'darwin') {
        mkdirSync(dirname(statePath), { recursive: true, mode: 0o755 });
        const tmp = `${statePath}.tmp.${String(process.pid)}.${randomBytes(6).toString('hex')}`;
        try {
          const fd = openSync(tmp, 'wx', 0o644);
          try {
            writeFileSync(fd, serialized, 'utf8');
            fsyncSync(fd);
          } finally {
            closeSync(fd);
          }
          renameSync(tmp, statePath);
        } catch (error) {
          rmSync(tmp, { force: true });
          throw error;
        }
        return;
      }
      if (!existsFn(sudoBin)) {
        throw new FanError(
          'PERMISSION_DENIED',
          loc(
            locale,
            `写入持久化状态需要 root 权限, 但找不到 ${sudoBin}`,
            `Administrator privileges are required to write persisted state, but ${sudoBin} was not found`,
          ),
          { details: { reason: 'missing_sudo', path: sudoBin } },
        );
      }
      if (!existsFn(helperBin)) {
        throw new FanError(
          'SMC_UNAVAILABLE',
          loc(
            locale,
            `缺少原生 AppleSMC 助手 (${helperBin}), 请重新安装 @iyowei/fan-cli 或 @iyowei/fan`,
            `Native AppleSMC helper binary is missing (${helperBin}); reinstall @iyowei/fan-cli or @iyowei/fan`,
          ),
          { details: { reason: 'missing_helper', path: helperBin } },
        );
      }
      // 交互模式保留 stdin='inherit' 供 sudo 密码/Touch ID 提示; 非交互 (`--json`) 强制 `-n` + 超时禁止阻塞 `/dev/tty`
      const sudoArgs = nonInteractive
        ? ['-n', helperBin, 'write-state', statePath, serialized]
        : [helperBin, 'write-state', statePath, serialized];
      const res = spawnSyncFn(sudoBin, sudoArgs, {
        encoding: 'utf8',
        stdio: [nonInteractive ? 'ignore' : 'inherit', 'pipe', 'pipe'],
        ...(nonInteractive ? { timeout: writeTimeoutMs } : {}),
      });
      if (res.error !== undefined) {
        throw new FanError(
          'DAEMON_FAILED',
          loc(
            locale,
            `写入持久化状态进程失败: ${res.error.message}`,
            `Failed to spawn helper while writing persisted state: ${res.error.message}`,
          ),
          {
            cause: res.error,
            details: { reason: 'daemon_failed', detail: res.error.message },
          },
        );
      }
      if (res.status !== 0) {
        const msg = (res.stderr ?? '').trim();
        const denied = /password|sudoers|terminal/i.test(msg);
        throw new FanError(
          denied ? 'PERMISSION_DENIED' : 'DAEMON_FAILED',
          denied
            ? loc(
                locale,
                msg !== '' ? msg : `写入持久化状态需要管理员权限: ${statePath}`,
                'Administrator privileges required (sudo authentication cancelled or denied)',
              )
            : loc(
                locale,
                msg !== '' ? msg : `写入持久化状态失败: ${statePath}`,
                msg !== ''
                  ? `Failed to write persisted state: ${msg}`
                  : `Failed to write persisted state: ${statePath}`,
              ),
          {
            details: denied
              ? { reason: 'sudo_denied', detail: msg }
              : {
                  reason: 'daemon_failed',
                  detail: msg !== '' ? msg : `Failed to write ${statePath}`,
                },
          },
        );
      }
    },
  };
  if (statePathFromEnv) ENV_SOURCED_STATE_STORES.add(store);
  return store;
}

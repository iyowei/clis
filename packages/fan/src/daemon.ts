/**
 * macOS `LaunchDaemon` 管理 (`com.iyowei.fan`):
 * 安装、卸载、无损升级迁移 (旧版 Python `fan-daemon.py` -> 原生 Universal Mach-O `fan-helper`)
 * 与状态查询开机及睡眠唤醒自动恢复服务。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, lstatSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { FanError } from './errors.ts';
import {
  DEFAULT_DAEMON_SOCKET_PATH,
  createMacOsDaemonIpc,
  resolveDaemonSocketPath,
} from './ipc.ts';
import { type FanLocale, formatSystemErrorDetail, loc } from './locale.ts';
import {
  FAN_HELPER_BIN_NAME,
  resolveNativeHelperPath,
  sha256FileSafe,
} from './native-helper.ts';
import { MACOS_SUDO_BIN } from './smc-apple.ts';
import {
  DEFAULT_FAN_DIR,
  DEFAULT_FAN_STATE_PATH,
  readPersistedState,
} from './state.ts';
import type {
  DaemonSyncReason,
  PersistDaemonStatus,
  PersistDaemonSyncResult,
} from './types.ts';

export const FAN_DAEMON_LABEL = 'com.iyowei.fan';
export const DEFAULT_DAEMON_SCRIPT_PATH = `${DEFAULT_FAN_DIR}/${FAN_HELPER_BIN_NAME}`;
export const LEGACY_DAEMON_SCRIPT_PATH = `${DEFAULT_FAN_DIR}/fan-daemon.py`;
export const DEFAULT_PLIST_PATH = `/Library/LaunchDaemons/${FAN_DAEMON_LABEL}.plist`;
export const DEFAULT_DAEMON_LOG_PATH = '/var/log/iyowei-fan.log';
export const MACOS_LAUNCHCTL_BIN = '/bin/launchctl';

export interface DaemonPaths {
  plistPath?: string;
  daemonScriptPath?: string;
  statePath?: string;
  socketPath?: string;
  logPath?: string;
  /** 随包分发的原生 `fan-helper` 源二进制路径覆写 */
  helperBin?: string;
  /** @deprecated 不再使用, 保留可选字段以兼容旧调用方 */
  python3Bin?: string;
  sudoBin?: string;
  launchctlBin?: string;
  platform?: NodeJS.Platform;
  env?: Record<string, string | undefined>;
  geteuid?: () => number;
  exists?: (path: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
  probeIpc?: (socketPath: string) => boolean;
  /** 仅在非 root 且确需触发 sudo 同步守护前回调一次, 供 CLI 给出温和提示 */
  onBeforeElevate?: (reason: DaemonSyncReason) => void;
  statusTimeoutMs?: number;
  writeTimeoutMs?: number;
  /** 非交互模式 (如 `--json`): 向 `/usr/bin/sudo` 传入 `-n` 并附超时, 禁止打开 `/dev/tty` 阻塞等待输入 */
  nonInteractive?: boolean;
  locale?: FanLocale;
}

const XML_ENTITIES: Readonly<Record<string, string>> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&apos;',
};
const escapeXml = (value: string): string =>
  value.replace(/[&<>"']/g, (ch) => XML_ENTITIES[ch] ?? ch);

/** 生成 `/Library/LaunchDaemons/com.iyowei.fan.plist` 内容 (直接启动原生 `fan-helper daemon`) */
export function buildLaunchDaemonPlist(options: {
  label?: string;
  daemonScriptPath?: string;
  statePath?: string;
  socketPath?: string;
  logPath?: string;
  /** @deprecated 不再使用, 保留可选字段以兼容旧调用方 */
  python3Bin?: string;
}): string {
  const label = escapeXml(options.label ?? FAN_DAEMON_LABEL);
  const helper = escapeXml(
    options.daemonScriptPath ?? DEFAULT_DAEMON_SCRIPT_PATH,
  );
  const state = escapeXml(options.statePath ?? DEFAULT_FAN_STATE_PATH);
  const sock = escapeXml(options.socketPath ?? DEFAULT_DAEMON_SOCKET_PATH);
  const log = escapeXml(options.logPath ?? DEFAULT_DAEMON_LOG_PATH);

  return `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>${helper}</string>
    <string>daemon</string>
    <string>--state</string>
    <string>${state}</string>
    <string>--socket</string>
    <string>${sock}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>${log}</string>
  <key>StandardErrorPath</key>
  <string>${log}</string>
</dict>
</plist>
`;
}

function resolveLegacyDaemonPath(daemonScriptPath: string): string | null {
  const candidate = join(dirname(daemonScriptPath), 'fan-daemon.py');
  return candidate !== daemonScriptPath ? candidate : null;
}

function resolvePaths(opts: DaemonPaths = {}) {
  const env = opts.env ?? process.env;
  const envState = env.FAN_STATE_PATH?.trim() || undefined;
  const envSock = env.FAN_SOCKET_PATH?.trim() || undefined;
  return {
    plistPath: opts.plistPath ?? DEFAULT_PLIST_PATH,
    daemonScriptPath: opts.daemonScriptPath ?? DEFAULT_DAEMON_SCRIPT_PATH,
    statePath: opts.statePath ?? envState ?? DEFAULT_FAN_STATE_PATH,
    socketPath: resolveDaemonSocketPath(opts.socketPath, env),
    statePathFromEnv: opts.statePath === undefined && envState !== undefined,
    socketPathFromEnv: !opts.socketPath?.trim() && envSock !== undefined,
    logPath: opts.logPath ?? DEFAULT_DAEMON_LOG_PATH,
    helperBin: opts.helperBin ?? resolveNativeHelperPath(),
    sudoBin: opts.sudoBin ?? MACOS_SUDO_BIN,
    launchctlBin: opts.launchctlBin ?? MACOS_LAUNCHCTL_BIN,
    platform: opts.platform ?? process.platform,
    geteuid:
      opts.geteuid ??
      (() => (typeof process.geteuid === 'function' ? process.geteuid() : -1)),
    exists: opts.exists ?? existsSync,
    spawnSyncFn: opts.spawnSyncFn ?? spawnSync,
    statusTimeoutMs: opts.statusTimeoutMs ?? 5_000,
    writeTimeoutMs: opts.writeTimeoutMs ?? 30_000,
    nonInteractive: opts.nonInteractive === true,
    locale: opts.locale,
  };
}

function assertTrustedPrivilegedPaths(
  paths: ReturnType<typeof resolvePaths>,
): void {
  const reject = (varName: string, actual: string): never => {
    throw new FanError(
      'PERMISSION_DENIED',
      loc(
        paths.locale,
        `特权守护操作禁止通过环境变量 ${varName} 覆写路径 (${actual})`,
        `Refused untrusted ${varName} environment override in privileged daemon operation (${actual})`,
      ),
      { details: { reason: 'untrusted_env_path', path: actual } },
    );
  };
  if (paths.statePathFromEnv && paths.statePath !== DEFAULT_FAN_STATE_PATH) {
    reject('FAN_STATE_PATH', paths.statePath);
  }
  if (
    paths.socketPathFromEnv &&
    paths.socketPath !== DEFAULT_DAEMON_SOCKET_PATH
  ) {
    reject('FAN_SOCKET_PATH', paths.socketPath);
  }
}

function assertDarwinHelper(paths: ReturnType<typeof resolvePaths>): void {
  if (paths.platform !== 'darwin') {
    throw new FanError(
      'UNSUPPORTED_PLATFORM',
      loc(
        paths.locale,
        `macOS LaunchDaemon 仅支持 darwin 平台 (当前: ${paths.platform})`,
        `macOS LaunchDaemon is only supported on macOS (current: ${paths.platform})`,
      ),
      { details: { reason: 'unsupported_platform', platform: paths.platform } },
    );
  }
  if (!paths.exists(paths.helperBin)) {
    throw new FanError(
      'SMC_UNAVAILABLE',
      loc(
        paths.locale,
        `缺少原生 AppleSMC 助手 (${paths.helperBin}), 请重新安装 @iyowei/fan-cli 或 @iyowei/fan`,
        `Native AppleSMC helper binary is missing (${paths.helperBin}); reinstall @iyowei/fan-cli or @iyowei/fan`,
      ),
      { details: { reason: 'missing_helper', path: paths.helperBin } },
    );
  }
}

/** 查询开机与睡眠唤醒持久化守护服务状态 (只读, 无需 sudo; 兼容识别旧版 `fan-daemon.py` 安装态) */
export function getPersistDaemonStatus(
  opts: DaemonPaths = {},
): PersistDaemonStatus {
  const paths = resolvePaths(opts);
  const legacyPyPath = resolveLegacyDaemonPath(paths.daemonScriptPath);
  const hasHelper = paths.exists(paths.daemonScriptPath);
  const hasLegacy = legacyPyPath !== null && paths.exists(legacyPyPath);
  const installed = paths.exists(paths.plistPath) && (hasHelper || hasLegacy);
  let running = false;
  if (paths.platform === 'darwin' && paths.exists(paths.launchctlBin)) {
    const res = paths.spawnSyncFn(
      paths.launchctlBin,
      ['print', `system/${FAN_DAEMON_LABEL}`],
      { stdio: 'ignore', timeout: paths.statusTimeoutMs },
    );
    running = res.error === undefined && res.status === 0;
  }
  let state = null;
  let stateError: string | undefined;
  try {
    state = readPersistedState(paths.statePath, paths.locale);
  } catch (error) {
    state = null;
    stateError = error instanceof Error ? error.message : String(error);
  }
  let ipcReady = false;
  if (running && paths.platform === 'darwin') {
    if (opts.probeIpc !== undefined) {
      ipcReady = opts.probeIpc(paths.socketPath);
    } else if (paths.exists(paths.socketPath)) {
      ipcReady = createMacOsDaemonIpc({
        socketPath: paths.socketPath,
        platform: paths.platform,
        helperBin: paths.helperBin,
        exists: paths.exists,
        spawnSyncFn: paths.spawnSyncFn,
        locale: paths.locale,
      }).ping();
    }
  }
  return {
    installed,
    running,
    label: FAN_DAEMON_LABEL,
    plistPath: paths.plistPath,
    daemonScriptPath: paths.daemonScriptPath,
    statePath: paths.statePath,
    socketPath: paths.socketPath,
    ipcReady,
    logPath: paths.logPath,
    state,
    ...(stateError !== undefined ? { stateError } : {}),
  };
}

function runPrivilegedHelper(
  paths: ReturnType<typeof resolvePaths>,
  subcommand: 'install-daemon' | 'uninstall-daemon',
  args: string[],
): void {
  const isRoot = paths.geteuid() === 0;
  if (!isRoot && !paths.exists(paths.sudoBin)) {
    throw new FanError(
      'PERMISSION_DENIED',
      loc(
        paths.locale,
        `管理 LaunchDaemon 需要 root 权限, 但找不到 ${paths.sudoBin}`,
        `Administrator privileges are required to manage LaunchDaemon, but ${paths.sudoBin} was not found`,
      ),
      { details: { reason: 'missing_sudo', path: paths.sudoBin } },
    );
  }
  const nonInteractive = paths.nonInteractive;
  const cmd = isRoot ? paths.helperBin : paths.sudoBin;
  const sudoPrefix = nonInteractive
    ? ['-n', paths.helperBin]
    : [paths.helperBin];
  const cmdArgs = isRoot
    ? [subcommand, ...args]
    : [...sudoPrefix, subcommand, ...args];
  const res = paths.spawnSyncFn(cmd, cmdArgs, {
    encoding: 'utf8',
    stdio: [isRoot || nonInteractive ? 'ignore' : 'inherit', 'pipe', 'pipe'],
    ...(isRoot || nonInteractive ? { timeout: paths.writeTimeoutMs } : {}),
  });
  if (res.error !== undefined) {
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        paths.locale,
        `执行 ${cmd} 失败: ${res.error.message}`,
        `Failed to execute ${cmd}: ${res.error.message}`,
      ),
      {
        cause: res.error,
        details: {
          reason: 'daemon_failed',
          detail: `${cmd}: ${res.error.message}`,
        },
      },
    );
  }
  if (res.status !== 0) {
    const rawMsg = (res.stderr ?? '').trim();
    const killedByUser =
      res.signal === 'SIGINT' || res.signal === 'SIGTERM' || res.status === 130;
    const denied =
      !isRoot && (killedByUser || /password|sudoers|terminal/i.test(rawMsg));
    if (denied) {
      throw new FanError(
        'PERMISSION_DENIED',
        loc(
          paths.locale,
          rawMsg !== '' ? rawMsg : '管理员权限未通过或已取消',
          'Administrator privileges required (sudo authentication cancelled or denied)',
        ),
        { details: { reason: 'sudo_denied', detail: rawMsg } },
      );
    }
    const friendly =
      rawMsg !== '' ? formatSystemErrorDetail(rawMsg, paths.locale) : '';
    const exitEn =
      res.signal !== null
        ? `signal ${res.signal}`
        : `exit code ${String(res.status)}`;
    const exitZh =
      res.signal !== null
        ? `信号 ${res.signal}`
        : `退出码 ${String(res.status)}`;
    throw new FanError(
      'DAEMON_FAILED',
      loc(
        paths.locale,
        friendly !== '' ? friendly : `操作 LaunchDaemon 失败 (${exitZh})`,
        friendly !== ''
          ? `LaunchDaemon operation failed: ${friendly}`
          : `LaunchDaemon operation failed (${exitEn})`,
      ),
      {
        details: {
          reason: 'daemon_failed',
          detail: friendly !== '' ? friendly : exitEn,
        },
      },
    );
  }
}

/** 安装并立即启动开机/睡眠唤醒恢复 `LaunchDaemon` (若存在旧版 `fan-daemon.py` 一并清理迁移) */
export function installPersistDaemon(
  opts: DaemonPaths = {},
): PersistDaemonStatus {
  const paths = resolvePaths(opts);
  assertDarwinHelper(paths);
  assertTrustedPrivilegedPaths(paths);
  const plistBody = buildLaunchDaemonPlist({
    label: FAN_DAEMON_LABEL,
    daemonScriptPath: paths.daemonScriptPath,
    statePath: paths.statePath,
    socketPath: paths.socketPath,
    logPath: paths.logPath,
  });
  runPrivilegedHelper(paths, 'install-daemon', [
    paths.plistPath,
    plistBody,
    paths.daemonScriptPath,
    FAN_DAEMON_LABEL,
    paths.launchctlBin,
  ]);
  if (opts.probeIpc === undefined && opts.spawnSyncFn === undefined) {
    createMacOsDaemonIpc({
      socketPath: paths.socketPath,
      platform: paths.platform,
      helperBin: paths.helperBin,
      exists: paths.exists,
      locale: paths.locale,
    }).waitReady(3_000);
  }
  return getPersistDaemonStatus(opts);
}

/** 停止并卸载开机/睡眠唤醒恢复 `LaunchDaemon` (传 purgeState=true 时同步清除 state.json、单文件日志并 rmdir 空支持目录) */
export function uninstallPersistDaemon(
  opts: DaemonPaths & { purgeState?: boolean } = {},
): PersistDaemonStatus {
  const paths = resolvePaths(opts);
  assertDarwinHelper(paths);
  assertTrustedPrivilegedPaths(paths);
  const args = [
    paths.plistPath,
    paths.daemonScriptPath,
    FAN_DAEMON_LABEL,
    paths.launchctlBin,
    paths.socketPath,
    ...(opts.purgeState === true ? ['1', paths.statePath, paths.logPath] : []),
  ];
  runPrivilegedHelper(paths, 'uninstall-daemon', args);
  return getPersistDaemonStatus(opts);
}

function readSafeText(
  filePath: string,
  existsFn: (path: string) => boolean,
): string | null {
  try {
    if (!existsFn(filePath) || lstatSync(filePath).isSymbolicLink()) {
      return null;
    }
    return readFileSync(filePath, 'utf8');
  } catch {
    return null;
  }
}

/**
 * 幂等确保 `LaunchDaemon` 已安装、运行且原生二进制/plist 与当前版本逐字节一致:
 * - 若已安装、正在运行、已装 `fan-helper` 摘要与当前包内二进制一致、plist 一致且无遗留 `fan-daemon.py`,
 *   免 `sudo` 直接返回 `action: 'unchanged'`;
 * - 若未安装、未运行、二进制或 plist 已升级、或仍为旧版 Python `fan-daemon.py`,
 *   自动安装/迁移重载并返回 `'installed'` 或 `'updated'`。
 */
export function ensurePersistDaemon(
  opts: DaemonPaths = {},
): PersistDaemonSyncResult {
  const paths = resolvePaths(opts);
  assertDarwinHelper(paths);

  const expectedPlist = buildLaunchDaemonPlist({
    label: FAN_DAEMON_LABEL,
    daemonScriptPath: paths.daemonScriptPath,
    statePath: paths.statePath,
    socketPath: paths.socketPath,
    logPath: paths.logPath,
  });

  const expectedBinSha = sha256FileSafe(paths.helperBin, paths.exists);
  const currentBinSha = sha256FileSafe(paths.daemonScriptPath, paths.exists);
  const currentPlist = readSafeText(paths.plistPath, paths.exists);
  const legacyPyPath = resolveLegacyDaemonPath(paths.daemonScriptPath);
  const hasLegacyPy = legacyPyPath !== null && paths.exists(legacyPyPath);
  const currentStatus = getPersistDaemonStatus(opts);

  if (
    currentStatus.installed &&
    currentStatus.running &&
    expectedBinSha !== null &&
    currentBinSha === expectedBinSha &&
    currentPlist === expectedPlist &&
    !hasLegacyPy
  ) {
    return { status: currentStatus, action: 'unchanged' };
  }

  const existedBefore =
    currentBinSha !== null ||
    currentPlist !== null ||
    hasLegacyPy ||
    currentStatus.installed;
  // 先校验特权路径来源合法性再通知调用方即将提权, 防止 untrusted_env_path 拒行前误触发提权提示
  assertTrustedPrivilegedPaths(paths);
  if (opts.onBeforeElevate !== undefined && paths.geteuid() !== 0) {
    const drifted =
      currentBinSha !== expectedBinSha || currentPlist !== expectedPlist;
    let reason: DaemonSyncReason = 'restart';
    if (hasLegacyPy) reason = 'migrate-legacy';
    else if (!existedBefore) reason = 'install';
    else if (drifted) reason = 'upgrade';
    opts.onBeforeElevate(reason);
  }
  const nextStatus = installPersistDaemon(opts);
  return {
    status: nextStatus,
    action: existedBefore ? 'updated' : 'installed',
    ...(hasLegacyPy ? { migratedFromLegacy: true } : {}),
  };
}

/**
 * `@iyowei/wake` 内部 SSH 中继发包与健康探测模块 (严禁由 package root 公开暴露)。
 *
 * 安全契约:
 * 1. 所有经 SSH 传向远端 shell 拼接的参数必须严格通过 `SAFE_REMOTE_TOKEN_RE` 校验;
 * 2. 一律使用 `execFile('ssh', ..., { shell: false })` + `--` 分隔符, 杜绝本地与远端命令注入;
 * 3. `BatchMode=yes` 保证无人值守或离线场景快速故障转移, 绝不挂起等待密码输入。
 */
import { execFile } from 'node:child_process';
import { accessSync, constants, statSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { sanitizeLine } from './display.ts';
import { WakeError, raceWithAbort, throwIfAborted } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import { validateSafeRelay } from './magic.ts';
import {
  assertSafeRemoteCommand,
  assertSafeRemoteToken,
  buildRemoteWakeArgs,
  parseRelayWakeOutput,
} from './relay-protocol.ts';
import type {
  RelayAttempt,
  WakeDoctorRelayResult,
  WakeRelayDeps,
  WakeTargetOptions,
} from './types.ts';

export { buildRemoteWakeArgs, parseRelayWakeOutput };

const WIN32_ABS_DIR_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_ABS_RE = /^[A-Za-z]:[/\\]/;

function isExecutableFile(
  filePath: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  try {
    if (!statSync(filePath).isFile()) return false;
    if (platform !== 'win32') accessSync(filePath, constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

export function resolveWindowsSystemRoot(
  env: NodeJS.ProcessEnv = process.env,
): string {
  const candidates = [env.SystemRoot, env.SYSTEMROOT, env.WINDIR, env.windir];
  for (const raw of candidates) {
    const trimmed = raw?.trim() ?? '';
    if (WIN32_DRIVE_ABS_RE.test(trimmed)) return trimmed;
  }
  return 'C:\\Windows';
}

export function resolveAbsoluteBinary(
  name: string,
  standardPaths: readonly string[],
  platform: NodeJS.Platform = process.platform,
  deps?: {
    pathEnv?: string;
    exists?: (p: string) => boolean;
    preferStandardFirst?: boolean;
  },
): string | null {
  const probe = deps?.exists ?? ((p: string) => isExecutableFile(p, platform));
  const preferStandard = deps?.preferStandardFirst !== false;
  const findStandard = (): string | null => {
    for (const standard of standardPaths) {
      if (probe(standard)) return standard;
    }
    return null;
  };
  const findInPath = (): string | null => {
    const isWin = platform === 'win32';
    const rawPath =
      deps?.pathEnv ??
      (process.env.PATH?.trim() || process.env.Path?.trim() || '');
    const pathSep = isWin ? ';' : ':';
    const pathApi = isWin ? win32 : posix;
    // Windows 仅搜原生可执行体 (.exe/.com), 绝不把 .cmd 裸传 execFile (防 Node 22.18+ EINVAL)
    const suffixes = isWin ? ['.exe', '.com'] : [''];
    for (const dir of rawPath.split(pathSep)) {
      const clean = dir.trim().replace(/^"|"$/g, '');
      if (clean === '') continue;
      const isAbs = isWin
        ? WIN32_ABS_DIR_RE.test(clean)
        : clean.startsWith('/');
      if (!isAbs) continue;
      for (const ext of suffixes) {
        const candidate = pathApi.join(clean, `${name}${ext}`);
        if (probe(candidate)) return candidate;
      }
    }
    return null;
  };
  const ordered = preferStandard
    ? [findStandard, findInPath]
    : [findInPath, findStandard];
  for (const step of ordered) {
    const found = step();
    if (found !== null) return found;
  }
  return null;
}

function resolveSshBinary(): string | null {
  if (process.platform === 'win32') {
    const sysRoot = resolveWindowsSystemRoot();
    return resolveAbsoluteBinary('ssh', [
      win32.join(sysRoot, 'System32', 'OpenSSH', 'ssh.exe'),
    ]);
  }
  return resolveAbsoluteBinary('ssh', ['/usr/bin/ssh', '/usr/local/bin/ssh']);
}

interface ExecResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
  spawnFailed: boolean;
  aborted: boolean;
}

function runSshExec(
  relay: string,
  remoteArgs: readonly string[],
  timeoutMs: number,
  signal?: AbortSignal,
  locale?: WakeLocale,
): Promise<ExecResult> {
  const safeRelay = validateSafeRelay(relay, locale);
  if (remoteArgs.length === 0) {
    throw new WakeError(
      'RELAY_FAILED',
      loc(
        locale,
        '远端 SSH 命令不能为空',
        'Remote SSH command cannot be empty',
      ),
    );
  }
  if (signal?.aborted === true) {
    return Promise.resolve({
      code: 1,
      stdout: '',
      stderr: loc(locale, '操作已取消', 'Operation cancelled'),
      timedOut: false,
      spawnFailed: false,
      aborted: true,
    });
  }
  const safeArgs = [
    assertSafeRemoteCommand(remoteArgs[0]!, locale),
    ...remoteArgs
      .slice(1)
      .map((arg) => assertSafeRemoteToken(arg, 'remoteArg', locale)),
  ];
  const connectSec = Math.max(2, Math.min(15, Math.ceil(timeoutMs / 1000)));
  const sshArgs = [
    '-T',
    '-n',
    '-o',
    'BatchMode=yes',
    '-o',
    'ClearAllForwardings=yes',
    '-o',
    'ForwardAgent=no',
    '-o',
    'ControlMaster=no',
    '-o',
    `ConnectTimeout=${String(connectSec)}`,
    '-o',
    'ServerAliveInterval=3',
    '-o',
    'ServerAliveCountMax=2',
    '--',
    safeRelay,
    ...safeArgs,
  ];

  const sshBin = resolveSshBinary();
  if (sshBin === null) {
    return Promise.resolve({
      code: 1,
      stdout: '',
      stderr: loc(
        locale,
        '未找到可用的 ssh 可执行文件 (拒绝回退当前目录裸名调用)',
        'ssh executable not found in standard locations or absolute PATH',
      ),
      timedOut: false,
      spawnFailed: true,
      aborted: false,
    });
  }
  return new Promise((resolve) => {
    execFile(
      sshBin,
      sshArgs,
      {
        encoding: 'utf8',
        timeout: timeoutMs,
        windowsHide: true,
        ...(signal !== undefined ? { signal } : {}),
        env: { ...process.env, LC_ALL: 'C', LANG: 'C' },
      },
      (error, stdout, stderr) => {
        if (error === null) {
          resolve({
            code: 0,
            stdout: stdout ?? '',
            stderr: stderr ?? '',
            timedOut: false,
            spawnFailed: false,
            aborted: signal?.aborted === true,
          });
          return;
        }
        const errObj = error as NodeJS.ErrnoException & {
          killed?: boolean;
          code?: number | string;
        };
        const aborted = signal?.aborted === true || errObj.code === 'ABORT_ERR';
        const spawnFailed =
          !aborted &&
          typeof errObj.code === 'string' &&
          errObj.code !== 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER';
        const numericCode = typeof errObj.code === 'number' ? errObj.code : 1;
        resolve({
          code: numericCode,
          stdout: stdout ?? '',
          stderr: stderr ?? errObj.message ?? '',
          timedOut: !aborted && errObj.killed === true,
          spawnFailed,
          aborted,
        });
      },
    );
  });
}

function extractRelayReason(res: ExecResult, locale?: WakeLocale): string {
  if (res.aborted) return loc(locale, '操作已取消', 'Operation cancelled');
  if (res.timedOut)
    return loc(locale, 'SSH 中继响应超时', 'SSH jump host timed out');
  const cleaned = sanitizeLine(res.stderr || res.stdout);
  if (cleaned !== '') return cleaned;
  return loc(
    locale,
    `SSH 退出码 ${String(res.code)}`,
    `SSH exited with code ${String(res.code)}`,
  );
}

/** 通过指定 SSH 中继执行一次无等待的本地 WoL 唤醒 */
export async function runSshRelayWake(options: {
  relay: string;
  remoteArgs: readonly string[];
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: WakeLocale;
}): Promise<{
  ok: boolean;
  packetsSent?: number;
  destinations?: string[];
  reason?: string;
}> {
  const { locale } = options;
  const res = await runSshExec(
    options.relay,
    options.remoteArgs,
    options.timeoutMs,
    options.signal,
    locale,
  );
  if (res.aborted) {
    throw new WakeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (res.code !== 0) {
    return { ok: false, reason: extractRelayReason(res, locale) };
  }
  return parseRelayWakeOutput(res.stdout, locale);
}

/** 探测单个 SSH 中继的连通性与远端 `wake` CLI 安装状态 */
export async function probeSshRelay(options: {
  relay: string;
  timeoutMs: number;
  remoteWakeBin?: string;
  signal?: AbortSignal;
  locale?: WakeLocale;
}): Promise<WakeDoctorRelayResult> {
  const { locale } = options;
  const remoteBin = assertSafeRemoteCommand(
    options.remoteWakeBin ?? 'wake',
    locale,
  );
  const res = await runSshExec(
    options.relay,
    [remoteBin, '-V'],
    options.timeoutMs,
    options.signal,
    locale,
  );
  if (res.aborted) {
    throw new WakeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (res.code === 0) {
    const ver = sanitizeLine(res.stdout);
    return {
      relay: options.relay,
      reachable: true,
      remoteWakeAvailable: ver !== '',
      ...(ver !== '' ? { remoteWakeVersion: ver } : {}),
    };
  }
  const reason = extractRelayReason(res, locale);
  const sshReachable = !res.spawnFailed && !res.timedOut && res.code !== 255;
  return {
    relay: options.relay,
    reachable: sshReachable,
    remoteWakeAvailable: false,
    reason,
  };
}

/** 按顺序经配置的中继列表执行远程发包故障转移, 返回成功结果或全量尝试记录 */
export async function dispatchViaRelayList(options: {
  relays: readonly string[];
  remoteArgs: readonly string[];
  timeoutMs: number;
  dispatch?: WakeRelayDeps['dispatchViaRelay'];
  onProgress?: WakeTargetOptions['onProgress'];
  signal?: AbortSignal;
  locale?: WakeLocale;
}): Promise<{
  activeRelay?: string;
  packetsSent: number;
  destinations: string[];
  relayAttempts: RelayAttempt[];
}> {
  const { locale } = options;
  const remoteDispatch = options.dispatch ?? runSshRelayWake;
  const relayAttempts: RelayAttempt[] = [];
  for (let i = 0; i < options.relays.length; i += 1) {
    throwIfAborted(options.signal, locale);
    const relay = options.relays[i]!;
    options.onProgress?.({
      phase: 'relay',
      relay,
      index: i + 1,
      total: options.relays.length,
    });
    const res = await raceWithAbort(
      remoteDispatch({
        relay,
        remoteArgs: options.remoteArgs,
        timeoutMs: options.timeoutMs,
        ...(options.signal !== undefined ? { signal: options.signal } : {}),
        ...(locale !== undefined ? { locale } : {}),
      }),
      options.signal,
      locale,
    );
    throwIfAborted(options.signal, locale);
    relayAttempts.push({
      relay,
      ok: res.ok,
      ...(res.packetsSent !== undefined
        ? { packetsSent: res.packetsSent }
        : {}),
      ...(res.destinations !== undefined
        ? { destinations: res.destinations }
        : {}),
      ...(res.reason !== undefined ? { reason: res.reason } : {}),
    });
    if (res.ok) {
      return {
        activeRelay: relay,
        packetsSent: res.packetsSent ?? 1,
        destinations: res.destinations ?? [],
        relayAttempts,
      };
    }
  }
  return { packetsSent: 0, destinations: [], relayAttempts };
}

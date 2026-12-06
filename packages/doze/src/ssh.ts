/**
 * `@iyowei/doze` 内部 SSH 进程执行、OS 探测与只读诊断模块 (严禁由 package root 公开暴露)。
 *
 * 安全契约:
 * 1. 仅从系统标准路径或绝对 `PATH` 目录解析 `ssh` 绝对路径, 绝不裸调 `'ssh'` (防 Windows cwd 劫持);
 * 2. 所有远端传输调用一律经 `execFile(sshBin, ..., { shell: false })` + `--` 分隔符 + `BatchMode=yes` + 禁转发/复用 (`ControlMaster=no` / `ControlPath=none`),
 *    离线端点解析 `resolveSshEndpoint` 经 `execFile(sshBin, ['-G', '--', safeTarget])` 执行 (零网络连接);
 * 3. 所有远端休眠载荷均由 `payloads.ts` 闭环静态构造, 严禁透传任意自由 shell 字符串。
 */
import { execFile } from 'node:child_process';
import { accessSync, constants, statSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { sanitizeLine } from './display.ts';
import { parseRemoteDoctorOutput } from './doctor-parsers.ts';
import { DozeError } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import {
  parseRemoteDispatchOutput,
  parseSshConfigOutput,
  parseUnameOsOutput,
} from './parsers.ts';
import {
  buildLinuxDoctorArgs,
  buildMacosDoctorArgs,
  buildRemoteSleepArgs,
  buildWindowsDoctorArgs,
  buildWindowsProbeArgs,
} from './payloads.ts';
import type {
  DozeMode,
  DozeOs,
  DozeOsPreference,
  RemoteDoctorInspectResult,
  SshEndpointInfo,
} from './types.ts';
import { validateSafeSshTarget } from './validate.ts';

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

/** 定位系统标准路径或绝对 PATH 下的 `ssh` 可执行文件 */
export function resolveSshBinary(): string | null {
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

function execSshRaw(
  sshBin: string,
  args: readonly string[],
  timeoutMs: number,
  signal?: AbortSignal,
  locale?: DozeLocale,
): Promise<ExecResult> {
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
  return new Promise((resolve) => {
    execFile(
      sshBin,
      args,
      {
        encoding: 'utf8',
        shell: false,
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
          stderr: stderr || errObj.message || '',
          timedOut: !aborted && errObj.killed === true,
          spawnFailed,
          aborted,
        });
      },
    );
  });
}

function requireSshBin(locale?: DozeLocale): string {
  const sshBin = resolveSshBinary();
  if (sshBin === null) {
    throw new DozeError(
      'SSH_UNAVAILABLE',
      loc(
        locale,
        '未找到可用的 ssh 可执行文件 (拒绝回退当前目录裸名调用)',
        'ssh executable not found in standard locations or absolute PATH',
      ),
    );
  }
  return sshBin;
}

function buildSshTransportArgs(
  safeTarget: string,
  timeoutMs: number,
  remoteArgs: readonly string[],
): string[] {
  const connectSec = Math.max(2, Math.min(15, Math.ceil(timeoutMs / 1000)));
  return [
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
    'ControlPath=none',
    '-o',
    `ConnectTimeout=${String(connectSec)}`,
    '-o',
    'ServerAliveInterval=3',
    '-o',
    'ServerAliveCountMax=2',
    '--',
    safeTarget,
    ...remoteArgs,
  ];
}

function extractSshReason(res: ExecResult, locale?: DozeLocale): string {
  if (res.aborted) return loc(locale, '操作已取消', 'Operation cancelled');
  if (res.timedOut) return loc(locale, 'SSH 连接或执行超时', 'SSH timed out');
  const cleaned = sanitizeLine(res.stderr || res.stdout);
  if (cleaned !== '') return cleaned;
  return loc(
    locale,
    `SSH 退出码 ${String(res.code)}`,
    `SSH exited with code ${String(res.code)}`,
  );
}

/** 经本地 `ssh -G` 纯离线解析目标主机的生效 HostName、Port 与 ProxyJump 信息 */
export async function resolveSshEndpoint(options: {
  ssh: string;
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}): Promise<SshEndpointInfo | null> {
  const safeTarget = validateSafeSshTarget(options.ssh, options.locale);
  const sshBin = resolveSshBinary();
  if (sshBin === null) return null;
  const res = await execSshRaw(
    sshBin,
    ['-G', '--', safeTarget],
    Math.min(5_000, options.timeoutMs),
    options.signal,
    options.locale,
  );
  if (res.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(options.locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (res.code !== 0) return null;
  return parseSshConfigOutput(res.stdout);
}

/** 探测远端主机操作系统 (先试 `uname -s`, 非 SSH 故障时再用 PowerShell 兜底识别 Windows) */
export async function detectRemoteOs(options: {
  ssh: string;
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}): Promise<DozeOs> {
  const { locale, timeoutMs, signal } = options;
  const safeTarget = validateSafeSshTarget(options.ssh, locale);
  const sshBin = requireSshBin(locale);

  const unameRes = await execSshRaw(
    sshBin,
    buildSshTransportArgs(safeTarget, timeoutMs, ['uname', '-s']),
    timeoutMs,
    signal,
    locale,
  );
  if (unameRes.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (unameRes.spawnFailed || unameRes.timedOut || unameRes.code === 255) {
    throw new DozeError('SSH_FAILED', extractSshReason(unameRes, locale));
  }
  if (unameRes.code === 0) {
    const parsed = parseUnameOsOutput(unameRes.stdout);
    if (parsed !== null) return parsed;
  }

  const winRes = await execSshRaw(
    sshBin,
    buildSshTransportArgs(safeTarget, timeoutMs, buildWindowsProbeArgs()),
    timeoutMs,
    signal,
    locale,
  );
  if (winRes.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (winRes.spawnFailed || winRes.timedOut || winRes.code === 255) {
    throw new DozeError('SSH_FAILED', extractSshReason(winRes, locale));
  }
  if (winRes.code === 0 && winRes.stdout.includes('DOZE_OS=windows')) {
    return 'windows';
  }
  throw new DozeError(
    'OS_DETECT_FAILED',
    loc(
      locale,
      '无法自动识别远端操作系统, 请通过 --os windows|linux|macos 显式指定',
      'Could not auto-detect remote OS; specify --os windows|linux|macos explicitly',
    ),
  );
}

/** 经 SSH 下发跨 OS 脱离休眠载荷并严格核验回执 */
export async function dispatchRemoteSleep(options: {
  ssh: string;
  os: DozeOs;
  mode: DozeMode;
  delayMs: number;
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}): Promise<{ remoteCommand?: string }> {
  const { locale, os, mode, delayMs, timeoutMs, signal } = options;
  const safeTarget = validateSafeSshTarget(options.ssh, locale);
  const remoteArgs = buildRemoteSleepArgs(os, mode, delayMs, locale);
  const sshBin = requireSshBin(locale);

  const res = await execSshRaw(
    sshBin,
    buildSshTransportArgs(safeTarget, timeoutMs, remoteArgs),
    timeoutMs,
    signal,
    locale,
  );
  if (res.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (res.spawnFailed || res.timedOut || res.code === 255) {
    throw new DozeError('SSH_FAILED', extractSshReason(res, locale));
  }
  return parseRemoteDispatchOutput(res.stdout, res.stderr, locale);
}

/** 轻量探测远端 SSH 是否仍可达 (用于 ProxyJump 场景下的下线确认轮询) */
export async function probeSshReachable(options: {
  ssh: string;
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}): Promise<boolean> {
  const { locale, timeoutMs, signal } = options;
  const safeTarget = validateSafeSshTarget(options.ssh, locale);
  const sshBin = resolveSshBinary();
  if (sshBin === null) return false;
  const res = await execSshRaw(
    sshBin,
    buildSshTransportArgs(safeTarget, timeoutMs, ['exit', '0']),
    timeoutMs,
    signal,
    locale,
  );
  if (res.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  return !res.spawnFailed && !res.timedOut && res.code !== 255;
}

/** 只读巡检远端主机 OS、休眠特权/命令可用性与活跃睡眠阻塞项 (绝不触发休眠) */
export async function inspectRemoteHost(options: {
  ssh: string;
  osPreference: DozeOsPreference;
  timeoutMs: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}): Promise<{
  reachable: boolean;
  inspect?: RemoteDoctorInspectResult;
  reason?: string;
}> {
  const { locale, osPreference, timeoutMs, signal } = options;
  const safeTarget = validateSafeSshTarget(options.ssh, locale);
  const sshBin = resolveSshBinary();
  if (sshBin === null) {
    return {
      reachable: false,
      reason: loc(
        locale,
        '未找到可用的 ssh 可执行文件',
        'ssh executable not found',
      ),
    };
  }

  let resolvedOs: DozeOs;
  if (osPreference === 'auto') {
    try {
      resolvedOs = await detectRemoteOs({
        ssh: safeTarget,
        timeoutMs,
        ...(signal !== undefined ? { signal } : {}),
        ...(locale !== undefined ? { locale } : {}),
      });
    } catch (error) {
      if (error instanceof DozeError && error.code === 'CANCELLED') throw error;
      const reachable =
        error instanceof DozeError && error.code === 'OS_DETECT_FAILED';
      return {
        reachable,
        reason: (error as Error).message,
      };
    }
  } else {
    resolvedOs = osPreference;
  }

  let doctorArgs: string[];
  if (resolvedOs === 'windows') doctorArgs = buildWindowsDoctorArgs();
  else if (resolvedOs === 'linux') doctorArgs = buildLinuxDoctorArgs();
  else doctorArgs = buildMacosDoctorArgs();

  const res = await execSshRaw(
    sshBin,
    buildSshTransportArgs(safeTarget, timeoutMs, doctorArgs),
    timeoutMs,
    signal,
    locale,
  );
  if (res.aborted) {
    throw new DozeError(
      'CANCELLED',
      loc(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (res.spawnFailed || res.timedOut || res.code === 255) {
    return { reachable: false, reason: extractSshReason(res, locale) };
  }

  return {
    reachable: true,
    inspect: parseRemoteDoctorOutput(
      resolvedOs,
      res.stdout,
      locale,
      res.stderr,
    ),
  };
}

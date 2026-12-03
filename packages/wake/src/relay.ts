/**
 * `@iyowei/wake` 内部 SSH 中继发包与健康探测模块 (严禁由 package root 公开暴露)。
 *
 * 安全契约:
 * 1. 所有经 SSH 传向远端 shell 拼接的参数必须严格通过 `SAFE_REMOTE_TOKEN_RE` 校验;
 * 2. 一律使用 `execFile('ssh', ..., { shell: false })` + `--` 分隔符, 杜绝本地与远端命令注入;
 * 3. `BatchMode=yes` 保证无人值守或离线场景快速故障转移, 绝不挂起等待密码输入。
 */
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { sanitizeLine } from './display.ts';
import {
  normalizeMacList,
  validateBroadcastIpv4,
  validatePort,
  validateSafeHost,
  validateSafeRelay,
  validateTargetName,
} from './magic.ts';
import type { WakeDoctorRelayResult } from './types.ts';

const SAFE_REMOTE_TOKEN_RE = /^[a-zA-Z0-9._:@-]+$/;
const SAFE_REMOTE_BIN_RE = /^[a-zA-Z0-9._/@~-]+$/;

function assertSafeRemoteToken(token: string, context: string): string {
  if (!SAFE_REMOTE_TOKEN_RE.test(token)) {
    throw new Error(`拒绝不安全的远程 SSH 参数 (${context}): ${token}`);
  }
  return token;
}

function assertSafeRemoteCommand(bin: string): string {
  const trimmed = bin.trim();
  if (
    trimmed === '' ||
    trimmed.startsWith('-') ||
    trimmed.includes('..') ||
    !SAFE_REMOTE_BIN_RE.test(trimmed)
  ) {
    throw new Error(`拒绝不安全的远端 wake 可执行路径: ${bin}`);
  }
  return trimmed;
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
): string {
  const probe = deps?.exists ?? existsSync;
  const preferStandard = deps?.preferStandardFirst !== false;
  const findStandard = (): string | null => {
    for (const standard of standardPaths) {
      if (probe(standard)) return standard;
    }
    return null;
  };
  const findInPath = (): string | null => {
    const isWin = platform === 'win32';
    const rawPath = deps?.pathEnv ?? process.env.PATH ?? process.env.Path ?? '';
    const pathSep = isWin ? ';' : ':';
    const pathApi = isWin ? win32 : posix;
    const suffixes = isWin ? ['.exe', '.cmd', ''] : [''];
    for (const dir of rawPath.split(pathSep)) {
      const clean = dir.trim().replace(/^"|"$/g, '');
      if (clean === '' || !pathApi.isAbsolute(clean)) continue;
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
  return name;
}

function resolveSshBinary(): string {
  if (process.platform === 'win32') {
    const sysRoot = process.env.SystemRoot ?? 'C:\\Windows';
    return resolveAbsoluteBinary('ssh', [
      win32.join(sysRoot, 'System32', 'OpenSSH', 'ssh.exe'),
    ]);
  }
  return resolveAbsoluteBinary('ssh', ['/usr/bin/ssh', '/usr/local/bin/ssh']);
}

/** 构造发往中继节点上 `wake` 的安全命令行参数列表 */
export function buildRemoteWakeArgs(options: {
  targetName?: string;
  macs?: readonly string[];
  host?: string;
  port?: number;
  broadcast?: readonly string[];
  remoteWakeBin?: string;
}): string[] {
  const remoteBin = assertSafeRemoteCommand(options.remoteWakeBin ?? 'wake');
  const args: string[] = [remoteBin];

  if (options.macs !== undefined && options.macs.length > 0) {
    const cleanMacs = normalizeMacList(options.macs);
    for (const mac of cleanMacs) {
      args.push('--mac', assertSafeRemoteToken(mac, 'mac'));
    }
    if (options.host !== undefined) {
      args.push(
        '--host',
        assertSafeRemoteToken(validateSafeHost(options.host), 'host'),
      );
    }
    if (options.port !== undefined) {
      args.push('--port', String(validatePort(options.port)));
    }
    for (const bcast of options.broadcast ?? []) {
      args.push(
        '--broadcast',
        assertSafeRemoteToken(validateBroadcastIpv4(bcast), 'broadcast'),
      );
    }
  } else if (options.targetName !== undefined) {
    args.push(
      assertSafeRemoteToken(validateTargetName(options.targetName), 'target'),
    );
  } else {
    throw new Error('中继调用缺少目标名或 MAC 地址');
  }

  args.push('--local-only', '--no-wait', '--force', '--json');
  return args;
}

interface ExecResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

function runSshExec(
  relay: string,
  remoteArgs: readonly string[],
  timeoutMs: number,
): Promise<ExecResult> {
  const safeRelay = validateSafeRelay(relay);
  if (remoteArgs.length === 0) {
    throw new Error('远端 SSH 命令不能为空');
  }
  const safeArgs = [
    assertSafeRemoteCommand(remoteArgs[0]!),
    ...remoteArgs
      .slice(1)
      .map((arg) => assertSafeRemoteToken(arg, 'remoteArg')),
  ];
  const connectSec = Math.max(2, Math.min(15, Math.ceil(timeoutMs / 1000)));
  const sshArgs = [
    '-o',
    'BatchMode=yes',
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
  return new Promise((resolve) => {
    execFile(
      sshBin,
      sshArgs,
      {
        encoding: 'utf8',
        timeout: timeoutMs,
        windowsHide: true,
        env: { ...process.env, LC_ALL: 'C', LANG: 'C' },
      },
      (error, stdout, stderr) => {
        if (error === null) {
          resolve({
            code: 0,
            stdout: stdout ?? '',
            stderr: stderr ?? '',
            timedOut: false,
          });
          return;
        }
        const errObj = error as NodeJS.ErrnoException & {
          killed?: boolean;
          code?: number | string;
        };
        const numericCode = typeof errObj.code === 'number' ? errObj.code : 1;
        resolve({
          code: numericCode,
          stdout: stdout ?? '',
          stderr: stderr ?? errObj.message ?? '',
          timedOut: errObj.killed === true,
        });
      },
    );
  });
}

function extractRelayReason(res: ExecResult): string {
  if (res.timedOut) return 'SSH 中继响应超时';
  const cleaned = sanitizeLine(res.stderr || res.stdout);
  if (cleaned !== '') return cleaned;
  return `SSH 退出码 ${String(res.code)}`;
}

/** 严格解析远端 `wake --json` 输出: 非法 JSON 或 `ok !== true` 一律判为失败防假阳性 */
export function parseRelayWakeOutput(stdout: string): {
  ok: boolean;
  packetsSent?: number;
  destinations?: string[];
  reason?: string;
} {
  let parsed: unknown;
  try {
    parsed = JSON.parse(stdout);
  } catch {
    const preview = sanitizeLine(stdout);
    return {
      ok: false,
      reason:
        preview !== ''
          ? `远端 wake 返回了无效 JSON: ${preview}`
          : '远端 wake 未返回合法 JSON 响应',
    };
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return { ok: false, reason: '远端 wake JSON 响应格式异常 (非对象)' };
  }
  const obj = parsed as {
    ok?: unknown;
    packetsSent?: unknown;
    destinations?: unknown;
    error?: { message?: unknown };
  };
  if (obj.ok !== true) {
    const errMsg =
      typeof obj.error?.message === 'string'
        ? sanitizeLine(obj.error.message)
        : '';
    return {
      ok: false,
      reason: errMsg !== '' ? errMsg : '远端 wake 报告执行失败 (ok !== true)',
    };
  }
  const packetsSent =
    typeof obj.packetsSent === 'number' && Number.isFinite(obj.packetsSent)
      ? obj.packetsSent
      : 1;
  const destinations = Array.isArray(obj.destinations)
    ? obj.destinations.filter((d): d is string => typeof d === 'string')
    : [];
  return {
    ok: true,
    packetsSent,
    destinations,
  };
}

/** 通过指定 SSH 中继执行一次无等待的本地 WoL 唤醒 */
export async function runSshRelayWake(options: {
  relay: string;
  remoteArgs: readonly string[];
  timeoutMs: number;
}): Promise<{
  ok: boolean;
  packetsSent?: number;
  destinations?: string[];
  reason?: string;
}> {
  const res = await runSshExec(
    options.relay,
    options.remoteArgs,
    options.timeoutMs,
  );
  if (res.code !== 0) {
    return { ok: false, reason: extractRelayReason(res) };
  }
  return parseRelayWakeOutput(res.stdout);
}

/** 探测单个 SSH 中继的连通性与远端 `wake` CLI 安装状态 */
export async function probeSshRelay(options: {
  relay: string;
  timeoutMs: number;
  remoteWakeBin?: string;
}): Promise<WakeDoctorRelayResult> {
  const remoteBin = assertSafeRemoteCommand(options.remoteWakeBin ?? 'wake');
  const res = await runSshExec(
    options.relay,
    [remoteBin, '-V'],
    options.timeoutMs,
  );
  if (res.code === 0) {
    const ver = sanitizeLine(res.stdout);
    return {
      relay: options.relay,
      reachable: true,
      remoteWakeAvailable: ver !== '',
      ...(ver !== '' ? { remoteWakeVersion: ver } : {}),
    };
  }
  const reason = extractRelayReason(res);
  const sshReachable = res.code !== 255 && !res.timedOut;
  return {
    relay: options.relay,
    reachable: sshReachable,
    remoteWakeAvailable: false,
    reason,
  };
}

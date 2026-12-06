/**
 * `@iyowei/doze` 内部远端输出与本地 `ssh -G` 纯解析器 (零 I/O, 严禁由 package root 公开暴露)。
 */
import { sanitizeLine } from './display.ts';
import { DozeError, type DozeErrorCode } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import type { DozeOs, SleepBlocker, SshEndpointInfo } from './types.ts';

const DOZE_JSON_PREFIX = 'DOZE_JSON:';

/** 解析 `ssh -G -- <target>` 的标准输出, 提取生效 hostname / port / user / proxyJump / proxyCommand */
export function parseSshConfigOutput(stdout: string): SshEndpointInfo | null {
  let hostname: string | undefined;
  let port = 22;
  let user: string | undefined;
  let proxyJump: string | undefined;
  let proxyCommand: string | undefined;

  for (const rawLine of stdout.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed === '') continue;
    const sp = trimmed.indexOf(' ');
    if (sp <= 0) continue;
    const key = trimmed.slice(0, sp).toLowerCase();
    const val = trimmed.slice(sp + 1).trim();
    if (val === '') continue;

    if (key === 'hostname' && hostname === undefined) {
      hostname = val;
    } else if (key === 'port') {
      const parsed = Number(val);
      if (Number.isInteger(parsed) && parsed >= 1 && parsed <= 65535) {
        port = parsed;
      }
    } else if (key === 'user' && user === undefined) {
      user = val;
    } else if (
      key === 'proxyjump' &&
      proxyJump === undefined &&
      val.toLowerCase() !== 'none'
    ) {
      proxyJump = val;
    } else if (
      key === 'proxycommand' &&
      proxyCommand === undefined &&
      val.toLowerCase() !== 'none'
    ) {
      proxyCommand = val;
    }
  }

  if (
    hostname === undefined &&
    user === undefined &&
    proxyJump === undefined &&
    proxyCommand === undefined
  ) {
    return null;
  }
  return {
    ...(hostname !== undefined ? { hostname } : {}),
    port,
    ...(user !== undefined ? { user } : {}),
    ...(proxyJump !== undefined ? { proxyJump } : {}),
    ...(proxyCommand !== undefined ? { proxyCommand } : {}),
  };
}

/** 根据 `uname -s` 输出识别远端操作系统 (无法识别返回 `null`) */
export function parseUnameOsOutput(stdout: string): DozeOs | null {
  for (const rawLine of stdout.split(/\r?\n/)) {
    const token = rawLine.trim().toLowerCase();
    if (token === '') continue;
    if (token === 'darwin') return 'macos';
    if (token === 'linux') return 'linux';
    if (
      token.startsWith('mingw') ||
      token.startsWith('msys') ||
      token.startsWith('cygwin') ||
      token === 'windows_nt'
    ) {
      return 'windows';
    }
  }
  return null;
}

export function extractMarkedJsonObject(
  stdout: string,
): Record<string, unknown> | null {
  const lines = stdout.split(/\r?\n/);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i]!.trim();
    if (!line.startsWith(DOZE_JSON_PREFIX)) continue;
    const rawJson = line.slice(DOZE_JSON_PREFIX.length).trim();
    try {
      const parsed: unknown = JSON.parse(rawJson);
      if (
        parsed !== null &&
        typeof parsed === 'object' &&
        !Array.isArray(parsed)
      ) {
        return parsed as Record<string, unknown>;
      }
    } catch {
      return null;
    }
  }
  return null;
}

export function parseKvMarkers(stdout: string): Record<string, string> {
  const map: Record<string, string> = {};
  for (const rawLine of stdout.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line.startsWith('DOZE_')) continue;
    const eq = line.indexOf('=');
    if (eq <= 5) continue;
    map[line.slice(0, eq)] = line.slice(eq + 1).trim();
  }
  return map;
}

function mapRemoteErrorCode(raw: string | undefined): DozeErrorCode {
  switch (raw) {
    case 'PERMISSION_DENIED':
      return 'PERMISSION_DENIED';
    case 'UNSUPPORTED_MODE':
      return 'UNSUPPORTED_MODE';
    case 'COMMAND_UNAVAILABLE':
      return 'COMMAND_UNAVAILABLE';
    default:
      return 'SSH_FAILED';
  }
}

function localizeRemoteError(
  code: DozeErrorCode,
  extra: { win32Error?: number; rawMessage?: string },
  locale?: DozeLocale,
): string {
  if (code === 'PERMISSION_DENIED') {
    if (extra.win32Error !== undefined) {
      return loc(
        locale,
        `远端缺少休眠特权 SeShutdownPrivilege (Win32 错误 ${String(extra.win32Error)})`,
        `Remote account lacks SeShutdownPrivilege (Win32 error ${String(extra.win32Error)})`,
      );
    }
    return loc(
      locale,
      '远端账户缺少休眠权限 (请配置免密 sudo 或 logind/Polkit 休眠权限)',
      'Remote account lacks sleep permission (configure passwordless sudo or logind/Polkit policy)',
    );
  }
  if (code === 'UNSUPPORTED_MODE') {
    return loc(
      locale,
      '远端主机不支持或已禁用所请求的休眠模式',
      'Requested sleep/hibernation mode is disabled or unsupported on the remote host',
    );
  }
  if (code === 'COMMAND_UNAVAILABLE') {
    const suffix = extra.rawMessage
      ? `: ${sanitizeLine(extra.rawMessage)}`
      : '';
    return loc(
      locale,
      `远端缺少可用的休眠指令或 PowerShell 宿主不可用${suffix}`,
      `Required sleep command or PowerShell host is unavailable on remote host${suffix}`,
    );
  }
  if (extra.rawMessage) return sanitizeLine(extra.rawMessage);
  return loc(locale, '远端休眠执行失败', 'Remote sleep dispatch failed');
}

/** 解析远端休眠下发输出 (兼容 Windows `DOZE_JSON:` 与 POSIX `DOZE_OK=1` 标记, 原生双语报错防假阳性) */
export function parseRemoteDispatchOutput(
  stdout: string,
  stderr: string,
  locale?: DozeLocale,
): { remoteCommand?: string } {
  const jsonObj = extractMarkedJsonObject(stdout);
  if (jsonObj !== null) {
    if (jsonObj.ok === true && jsonObj.dispatched === true) {
      const cmd =
        typeof jsonObj.command === 'string' && jsonObj.command.trim() !== ''
          ? sanitizeLine(jsonObj.command)
          : undefined;
      return cmd !== undefined ? { remoteCommand: cmd } : {};
    }
    const code = mapRemoteErrorCode(
      typeof jsonObj.code === 'string' ? jsonObj.code : undefined,
    );
    const win32Error =
      typeof jsonObj.win32Error === 'number' ? jsonObj.win32Error : undefined;
    const rawMessage =
      typeof jsonObj.message === 'string' && jsonObj.message.trim() !== ''
        ? jsonObj.message
        : undefined;
    throw new DozeError(
      code,
      localizeRemoteError(code, { win32Error, rawMessage }, locale),
    );
  }

  const kv = parseKvMarkers(stdout);
  if (kv.DOZE_OK === '1') {
    const cmd = kv.DOZE_CMD ? sanitizeLine(kv.DOZE_CMD) : undefined;
    return cmd !== undefined ? { remoteCommand: cmd } : {};
  }
  if (kv.DOZE_ERR !== undefined) {
    const code = mapRemoteErrorCode(kv.DOZE_ERR);
    throw new DozeError(
      code,
      localizeRemoteError(code, { rawMessage: kv.DOZE_MSG }, locale),
    );
  }

  const preview = sanitizeLine(stderr || stdout);
  throw new DozeError(
    'SSH_FAILED',
    preview !== ''
      ? loc(
          locale,
          `远端未返回有效休眠回执: ${preview}`,
          `Remote host did not return a valid sleep acknowledgement: ${preview}`,
        )
      : loc(
          locale,
          '远端未返回有效休眠回执',
          'Remote host did not return a valid sleep acknowledgement',
        ),
  );
}

const WIN_POWERCFG_SECTIONS: ReadonlySet<string> = new Set([
  'DISPLAY',
  'SYSTEM',
  'AWAYMODE',
  'EXECUTION',
  'PERFBOOST',
  'ACTIVELOCKSCREEN',
]);

const WIN_POWERCFG_NONE_RE = /^(?:none\.?|无[。.]?)$/i;

/** 解析 Windows `powercfg /requests` 输出 (兼容英文与简体中文 Windows) */
export function parseWindowsPowercfgRequests(output: string): SleepBlocker[] {
  const blockers: SleepBlocker[] = [];
  let section: string | null = null;
  let pending: SleepBlocker | null = null;

  const flush = (): void => {
    if (pending !== null) {
      blockers.push(pending);
      pending = null;
    }
  };

  for (const rawLine of output.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed === '') {
      flush();
      continue;
    }
    const normalizedHeader = trimmed.replace(/：$/, ':');
    if (normalizedHeader === '执行:') {
      flush();
      section = 'EXECUTION';
      continue;
    }
    const secMatch = /^([A-Z]+):$/.exec(normalizedHeader);
    if (secMatch !== null && WIN_POWERCFG_SECTIONS.has(secMatch[1]!)) {
      flush();
      section = secMatch[1]!;
      continue;
    }
    if (section === null) continue;
    if (WIN_POWERCFG_NONE_RE.test(trimmed)) {
      flush();
      continue;
    }
    const procMatch = /^\[([A-Z0-9_ ]+)\]\s+(.+)$/.exec(trimmed);
    if (procMatch !== null) {
      flush();
      pending = {
        category: `${section}/${procMatch[1]!.trim()}`,
        process: sanitizeLine(procMatch[2]!, 140),
      };
      continue;
    }
    if (pending !== null && pending.reason === undefined) {
      pending = { ...pending, reason: sanitizeLine(trimmed, 140) };
    }
  }
  flush();
  return blockers;
}

/** 解析 Linux `systemd-inhibit --list --no-legend --mode=block` 输出, 仅筛选真正 `block` 且含 `sleep` 的条目 */
export function parseLinuxSystemdInhibit(output: string): SleepBlocker[] {
  const blockers: SleepBlocker[] = [];
  const rowRe =
    /^(.+?)\s+\d+\s+\S+\s+\d+\s+\S+\s+([a-z0-9:_-]+)\s+(.+?)\s+block$/i;
  for (const rawLine of output.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed === '') continue;
    const match = rowRe.exec(trimmed);
    if (match === null) continue;
    const who = sanitizeLine(match[1]!, 80);
    const what = match[2] ?? '';
    const why = sanitizeLine(match[3]!, 120);
    if (!/(?:^|:)sleep(?::|$)/i.test(what)) continue;
    blockers.push({
      category: 'systemd-inhibit',
      process: who,
      ...(why !== '' ? { reason: why } : {}),
    });
  }
  return blockers;
}

/** 解析 macOS `pmset -g assertions` 输出中实际阻止系统休眠的活跃断言 */
export function parseMacosPmsetAssertions(output: string): SleepBlocker[] {
  const blockers: SleepBlocker[] = [];
  const lineRe =
    /pid\s+\d+\(([^)]+)\):\s+\[[^\]]+\]\s+[\d:]+\s+(PreventSystemSleep|PreventUserIdleSystemSleep)\s+named:\s+"([^"]*)"/;
  for (const rawLine of output.split(/\r?\n/)) {
    const match = lineRe.exec(rawLine);
    if (match === null) continue;
    const proc = sanitizeLine(match[1]!, 80);
    const kind = match[2]!;
    const reason = sanitizeLine(match[3]!, 120);
    blockers.push({
      category: kind,
      process: proc,
      ...(reason !== '' ? { reason } : {}),
    });
  }
  return blockers;
}

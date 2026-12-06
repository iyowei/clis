/**
 * `@iyowei/doze` 内部远端只读诊断回执纯解析器 (零 I/O, 严禁由 package root 公开暴露)。
 */
import { sanitizeLine } from './display.ts';
import { type DozeLocale, loc } from './locale.ts';
import {
  extractMarkedJsonObject,
  parseKvMarkers,
  parseLinuxSystemdInhibit,
  parseMacosPmsetAssertions,
  parseWindowsPowercfgRequests,
} from './parsers.ts';
import type { DozeOs, RemoteDoctorInspectResult } from './types.ts';

function parseLogindAnswer(
  raw: string | undefined,
): 'yes' | 'challenge' | 'no' | 'na' | null {
  if (raw === undefined || raw === '') return null;
  const quoted = /"(yes|challenge|no|na)"/i.exec(raw);
  if (quoted !== null) {
    return quoted[1]!.toLowerCase() as 'yes' | 'challenge' | 'no' | 'na';
  }
  const bare = /\b(yes|challenge|no|na)\b/i.exec(raw);
  return bare !== null
    ? (bare[1]!.toLowerCase() as 'yes' | 'challenge' | 'no' | 'na')
    : null;
}

function parseWindowsDoctor(
  stdout: string,
  stderr: string,
  locale?: DozeLocale,
): RemoteDoctorInspectResult {
  const obj = extractMarkedJsonObject(stdout);
  if (obj === null) {
    const detail = sanitizeLine(stderr || stdout);
    return {
      os: 'windows',
      canSleep: false,
      blockers: [],
      reason:
        detail !== ''
          ? loc(
              locale,
              `无法解析 Windows 远端诊断输出: ${detail}`,
              `Failed to parse Windows remote diagnostics output: ${detail}`,
            )
          : loc(
              locale,
              '无法解析 Windows 远端诊断输出',
              'Failed to parse Windows remote diagnostics output',
            ),
    };
  }
  const canSleep = obj.canSleep === true;
  const hibernateAllowed =
    typeof obj.hibernateAllowed === 'boolean'
      ? obj.hibernateAllowed
      : undefined;
  const suspendAllowed =
    typeof obj.suspendAllowed === 'boolean' ? obj.suspendAllowed : undefined;
  const powercfgOut =
    typeof obj.powercfgOutput === 'string' ? obj.powercfgOutput : '';
  const powercfgOk = obj.powercfgOk === true;
  const blockers = powercfgOk ? parseWindowsPowercfgRequests(powercfgOut) : [];
  const blockersNote = !powercfgOk
    ? loc(
        locale,
        'powercfg /requests 需要管理员权限, 已跳过唤醒锁枚举',
        'powercfg /requests requires Administrator privileges; blocker list skipped',
      )
    : undefined;
  let reason: string | undefined;
  if (typeof obj.addTypeError === 'string' && obj.addTypeError.trim() !== '') {
    reason = loc(
      locale,
      `Windows PowerShell Add-Type 不可用: ${sanitizeLine(obj.addTypeError)}`,
      `Windows PowerShell Add-Type failed: ${sanitizeLine(obj.addTypeError)}`,
    );
  } else if (typeof obj.privError === 'number' && obj.privError !== 0) {
    reason = loc(
      locale,
      `缺少 SeShutdownPrivilege 休眠特权 (Win32 错误 ${String(obj.privError)})`,
      `Missing SeShutdownPrivilege (Win32 error ${String(obj.privError)})`,
    );
  }
  return {
    os: 'windows',
    canSleep,
    ...(hibernateAllowed !== undefined ? { hibernateAllowed } : {}),
    ...(suspendAllowed !== undefined ? { suspendAllowed } : {}),
    sleepCommand: 'PowrProf.dll::SetSuspendState',
    blockers,
    ...(blockersNote !== undefined ? { blockersNote } : {}),
    ...(reason !== undefined ? { reason } : {}),
  };
}

function parseLinuxDoctor(
  kv: Record<string, string>,
  blockerBody: string,
  stderr: string,
  locale?: DozeLocale,
): RemoteDoctorInspectResult {
  const cmd = kv.DOZE_CMD || undefined;
  const isRoot = kv.DOZE_ROOT === '1';
  const sudoSus = kv.DOZE_SUDO_SUSPEND === '1' || kv.DOZE_SUDO === '1';
  const sudoHib = kv.DOZE_SUDO_HIBERNATE === '1' || kv.DOZE_SUDO === '1';
  const logindSus = parseLogindAnswer(kv.DOZE_LOGIND_SUSPEND);
  const logindHib = parseLogindAnswer(kv.DOZE_LOGIND_HIBERNATE);
  const powerStates = (kv.DOZE_POWER_STATE ?? '').split(/\s+/).filter(Boolean);
  const hasDiskState = powerStates.length === 0 || powerStates.includes('disk');
  const blockers =
    kv.DOZE_INHIBIT_OK === '1' ? parseLinuxSystemdInhibit(blockerBody) : [];

  if (cmd === undefined) {
    const detail = sanitizeLine(stderr);
    return {
      os: 'linux',
      canSleep: false,
      hibernateAllowed: false,
      blockers,
      reason:
        detail !== ''
          ? loc(
              locale,
              `远端 Linux 缺少 systemctl / loginctl (${detail})`,
              `Remote Linux host is missing systemctl and loginctl (${detail})`,
            )
          : loc(
              locale,
              '远端 Linux 缺少 systemctl / loginctl',
              'Remote Linux host is missing systemctl and loginctl',
            ),
    };
  }

  const canSleep =
    (isRoot || sudoSus || logindSus === 'yes') && logindSus !== 'na';
  const hibernateAllowed =
    (isRoot || sudoHib || logindHib === 'yes') &&
    logindHib !== 'na' &&
    hasDiskState;
  const sleepCommand = `${!isRoot && sudoSus ? 'sudo -n ' : ''}${cmd} suspend`;
  let reason: string | undefined;
  if (!canSleep) {
    reason =
      logindSus === 'na'
        ? loc(
            locale,
            '远端 Linux logind 报告当前主机不支持睡眠',
            'Remote Linux logind reports suspend is unsupported on this host',
          )
        : loc(
            locale,
            '当前 SSH 账户缺少免密休眠权限 (可配置 sudoers NOPASSWD 或 Polkit 规则)',
            'SSH account lacks passwordless suspend permission (configure sudoers NOPASSWD or Polkit)',
          );
  }

  return {
    os: 'linux',
    canSleep,
    hibernateAllowed,
    sleepCommand,
    blockers,
    ...(reason !== undefined ? { reason } : {}),
  };
}

/** 解析远端只读诊断回执 (Windows JSON 或 Linux/macOS 分段标记) */
export function parseRemoteDoctorOutput(
  os: DozeOs,
  stdout: string,
  locale?: DozeLocale,
  stderr = '',
): RemoteDoctorInspectResult {
  if (os === 'windows') {
    return parseWindowsDoctor(stdout, stderr, locale);
  }

  const kv = parseKvMarkers(stdout);
  const blockStart = stdout.indexOf('DOZE_BLOCKERS_BEGIN');
  const blockEnd = stdout.indexOf('DOZE_BLOCKERS_END');
  const blockerBody =
    blockStart !== -1 && blockEnd > blockStart
      ? stdout.slice(blockStart + 'DOZE_BLOCKERS_BEGIN'.length, blockEnd)
      : '';

  if (os === 'linux') {
    return parseLinuxDoctor(kv, blockerBody, stderr, locale);
  }

  const hasPmset = kv.DOZE_PMSET === '1';
  const blockers = hasPmset ? parseMacosPmsetAssertions(blockerBody) : [];
  const detail = sanitizeLine(stderr);
  return {
    os: 'macos',
    canSleep: hasPmset,
    hibernateAllowed: false,
    ...(hasPmset ? { sleepCommand: '/usr/bin/pmset sleepnow' } : {}),
    blockers,
    ...(!hasPmset
      ? {
          reason:
            detail !== ''
              ? loc(
                  locale,
                  `远端 macOS 未找到 /usr/bin/pmset (${detail})`,
                  `/usr/bin/pmset not found on remote macOS host (${detail})`,
                )
              : loc(
                  locale,
                  '远端 macOS 未找到 /usr/bin/pmset',
                  '/usr/bin/pmset not found on remote macOS host',
                ),
        }
      : {}),
  };
}

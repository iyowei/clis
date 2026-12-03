/**
 * `@iyowei/fan-cli` CLI 错误标准化输出与双语转速错误引导格式化。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { isFanError } from '@iyowei/fan';

import { localizeFanStateDetailEn } from './render-primitives.ts';
import { paint } from './render.ts';

export function formatCliErrorLine(
  message: string,
  stderrColor: boolean,
): string {
  return stderrColor ? `  ${paint('✗', '1;31', true)} ${message}` : message;
}

export function emitCliError(
  errFn: ((line: string) => void) | undefined,
  stderrColor: boolean,
  wantJson: boolean,
  code: string,
  message: string,
): void {
  if (wantJson) {
    const payload = JSON.stringify({ ok: false, error: { code, message } });
    if (errFn !== undefined) {
      errFn(payload);
    } else {
      process.stderr.write(`${payload}\n`);
    }
    return;
  }
  if (errFn !== undefined) {
    errFn(message);
    return;
  }
  process.stderr.write(`${formatCliErrorLine(message, stderrColor)}\n`);
}

function isZeroSpeedToken(raw: string | undefined): boolean {
  if (raw === undefined) return false;
  const cleaned = raw.trim().replace(/rpm$/i, '').trim();
  return cleaned !== '' && Number(cleaned) === 0;
}

function formatOutOfRangeHint(
  received: string,
  minRpm: number,
  maxRpm: number,
  locale: Locale,
  rawMsg: string,
): string {
  const num = Number(received);
  if (!Number.isFinite(num)) return rawMsg;
  if (num > maxRpm) {
    return locale === 'zh'
      ? `${rawMsg} (拉满最高转速请用 fan max)`
      : `Target speed ${received} RPM is outside allowed range ${String(minRpm)}-${String(maxRpm)} RPM (use 'fan max' for full speed)`;
  }
  if (num >= 1 && num <= 100 && num < minRpm) {
    return locale === 'zh'
      ? `${rawMsg} (若想按百分比设置请加 %, 如 fan set ${received}%; 停转请用 fan auto)`
      : `Target speed ${received} RPM is outside allowed range ${String(minRpm)}-${String(maxRpm)} RPM (add '%' for percent e.g. 'fan set ${received}%', or use 'fan auto' to spin down)`;
  }
  if (num < minRpm) {
    return locale === 'zh'
      ? `${rawMsg} (最低保底请用 fan min, 停转请用 fan auto)`
      : `Target speed ${received} RPM is outside allowed range ${String(minRpm)}-${String(maxRpm)} RPM (use 'fan min' for minimum floor, or 'fan auto' to spin down)`;
  }
  return locale === 'zh'
    ? rawMsg
    : `Target speed ${received} RPM is outside allowed range ${String(minRpm)}-${String(maxRpm)} RPM`;
}

export function localizeFanError(
  error: unknown,
  locale: Locale,
  platform: NodeJS.Platform = process.platform,
): string {
  const msg = error instanceof Error ? error.message : String(error);
  if (!isFanError(error)) return msg;
  const d = error.details;

  if (error.code === 'INVALID_SPEED') {
    if (d?.reason === 'relative_speed_unsupported') {
      const received = d.received ?? '';
      return t(
        locale,
        `不支持相对增减写法 "${received}", 请直接指定目标 RPM 或百分比 (如 fan set 3000 或 fan set 60%)`,
        `Relative speed "${received}" is not supported; pass an absolute RPM or percentage (e.g. 'fan set 3000' or 'fan set 60%')`,
      );
    }
    if (d?.reason === 'invalid_speed_format') {
      const received = d.received ?? '';
      return t(
        locale,
        `无法识别的转速格式: ${received} (请输入正数 RPM 如 3000, 或百分比如 60%)`,
        `Unrecognized speed format: ${received} (pass positive RPM like 3000, or percentage like 60%)`,
      );
    }
    if (d?.reason === 'speed_out_of_range' && d.received !== undefined) {
      return formatOutOfRangeHint(
        d.received,
        d.minRpm ?? 0,
        d.maxRpm ?? 0,
        locale,
        msg,
      );
    }
    const rangeMatch =
      /目标转速\s+(\d+)\s+RPM\s+超出允许范围\s+(\d+)-(\d+)/.exec(msg);
    if (rangeMatch !== null) {
      return formatOutOfRangeHint(
        rangeMatch[1]!,
        Number(rangeMatch[2]),
        Number(rangeMatch[3]),
        locale,
        msg,
      );
    }
    if (d?.reason === 'invalid_rpm' || msg.startsWith('RPM 必须为正数')) {
      const received =
        d?.received ?? (/收到\s+(.+)$/.exec(msg)?.[1] ?? '').trim();
      const isZero = isZeroSpeedToken(received);
      if (locale === 'zh') {
        return isZero
          ? `${msg} (停转请用 fan auto; 最低保底请用 fan min, 加 --fixed 才锁定恒速)`
          : msg;
      }
      return isZero
        ? `RPM must be a positive number (received ${received}; use 'fan auto' to spin down, or 'fan min' for minimum speed floor, add --fixed to lock constant RPM)`
        : `RPM must be a positive number${received ? ` (received ${received})` : ''}`;
    }
    if (locale === 'zh') return msg;
    if (d?.reason === 'empty_speed' || msg === '转速不能为空') {
      return 'Target speed cannot be empty';
    }
    if (
      d?.reason === 'invalid_percent' ||
      msg.startsWith('百分比必须在 0% 到 100% 之间')
    ) {
      const received =
        d?.received ?? (/收到\s+(.+)$/.exec(msg)?.[1] ?? '').trim();
      return `Percentage must be between 0% and 100%${received ? ` (received ${received})` : ''}`;
    }
    return `Invalid speed specification (${msg})`;
  }

  if (locale === 'zh') return msg;

  switch (d?.reason) {
    case 'unsupported_platform':
      return `macOS AppleSMC fan control is only supported on macOS (current: ${d.platform ?? platform})`;
    case 'missing_helper':
      return `Native AppleSMC helper binary is missing (${d.path ?? 'assets/bin/fan-helper'}); reinstall @iyowei/fan-cli or @iyowei/fan`;
    case 'missing_python':
      return d.detail !== undefined && d.detail !== ''
        ? `Required macOS runtime helper is unavailable (${d.path ?? 'fan-helper'}): ${d.detail}`
        : `Required macOS runtime helper is missing (${d.path ?? 'fan-helper'}), cannot access AppleSMC`;
    case 'smc_service_unavailable':
      return `AppleSMC unavailable${d.detail ? `: ${d.detail}` : ''}`;
    case 'smc_timeout':
      return `Timed out ${d.elevate ? 'writing to' : 'reading from'} AppleSMC (${String(d.timeoutMs ?? 10_000)}ms)`;
    case 'smc_command_failed':
      return `AppleSMC command failed${d.detail ? `: ${d.detail}` : ''}`;
    case 'no_fans':
      return 'No controllable fans detected via AppleSMC';
    case 'invalid_fan_index':
      return `Invalid fan index ${String(d.fanIndex ?? '')} (available: 0..${String(d.maxIndex ?? 0)})`;
    case 'fan_not_found':
      return `Fan ${String(d.fanIndex ?? '')} not found`;
    case 'missing_sudo':
      return `Administrator privileges are required, but ${d.path ?? '/usr/bin/sudo'} was not found`;
    case 'sudo_denied':
      return 'Administrator privileges required (sudo authentication cancelled or denied)';
    case 'untrusted_env_path':
      return `Refused untrusted environment path override in privileged operation${d.path ? ` (${d.path})` : ''}`;
    case 'ipc_unavailable':
      return `Local daemon IPC socket is unavailable${d.detail ? `: ${d.detail}` : ''}`;
    case 'ipc_untrusted':
      return `Refused untrusted daemon IPC socket${d.path ? ` (${d.path})` : ''}${d.detail ? `: ${d.detail}` : ''}`;
    case 'ipc_unauthorized':
      return `Daemon IPC rejected unauthorized caller${d.detail ? `: ${d.detail}` : ''}`;
    case 'daemon_failed':
      return `LaunchDaemon operation failed${d.detail ? `: ${d.detail}` : ''}`;
    case 'state_corrupt':
      return `Corrupted fan state file${d.path ? ` (${d.path})` : ''}${d.detail ? `: ${d.detail}` : ''}`;
  }

  const daemonSyncMatch =
    /^硬件与持久化配置已更新, 但后台守护同步失败:\s*(.*)$/.exec(msg);
  if (daemonSyncMatch !== null) {
    const inner = localizeFanStateDetailEn(daemonSyncMatch[1]!)
      .replace(/^sudo 提权失败:\s*/, 'sudo authentication failed: ')
      .replace(
        /需要交互输入管理员密码/g,
        'interactive administrator password required',
      );
    return `Hardware & saved state updated, but background daemon sync failed: ${inner}`;
  }

  switch (error.code) {
    case 'UNSUPPORTED_PLATFORM': {
      const m = /\((?:当前平台|当前):\s*([^)]+)\)/.exec(msg);
      const current = m !== null ? m[1] : platform;
      return `macOS AppleSMC fan control is only supported on macOS (current: ${current})`;
    }
    case 'PERMISSION_DENIED':
      return 'Administrator privileges required (sudo authentication cancelled or denied)';
    case 'INVALID_FAN_INDEX': {
      const m = /(\d+).*\(可用范围:\s*([^)]+)\)/.exec(msg);
      if (m !== null) {
        return `Invalid fan index ${m[1]} (available: ${m[2]})`;
      }
      return msg.replace('无效的风扇编号', 'Invalid fan index');
    }
    case 'SMC_UNAVAILABLE':
      return msg === '未检测到受控风扇'
        ? 'No controllable fans detected via AppleSMC'
        : `AppleSMC unavailable: ${msg}`;
    case 'SMC_COMMAND_FAILED':
      return `AppleSMC command failed: ${msg}`;
    case 'DAEMON_FAILED':
      return `LaunchDaemon operation failed: ${localizeFanStateDetailEn(msg)}`;
    case 'STATE_CORRUPT':
      return `Corrupted fan state file: ${localizeFanStateDetailEn(msg)}`;
  }
}

export function detectAttemptedSubcommand(
  argv: readonly string[],
): string | undefined {
  const known = new Set([
    'status',
    'set',
    'max',
    'min',
    'auto',
    'apply',
    'persist',
    'lang',
    'update',
    'uninstall',
  ]);
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (tok === '--fan' || tok === '--lang') {
      const next = argv[i + 1];
      if (next !== undefined && (!next.startsWith('-') || /^-\d/.test(next))) {
        i += 1;
      }
      continue;
    }
    if (tok === '--' || tok.startsWith('-')) continue;
    if (known.has(tok)) return tok;
  }
  return undefined;
}

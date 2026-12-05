/**
 * `@iyowei/fan-cli` CLI 错误标准化输出与基于结构化 `FanError.code`/`details.reason` 的动作引导格式化。
 */
import {
  type Locale,
  sanitizeCliText,
  scopeValueFlagsForSubcommand,
  t,
} from '@iyowei/cli-i18n';
import { UNINSTALL_VALUE_FLAGS, UPDATE_VALUE_FLAGS } from '@iyowei/cli-updater';
import {
  type DaemonSyncReason,
  type FanErrorDetails,
  formatFanErrorFromDetails,
  formatSystemErrorDetail,
  isFanError,
} from '@iyowei/fan';

import { hintNoteLine, neutralLine } from './render-primitives.ts';
import { paint } from './render.ts';

export function formatDaemonElevateNotice(
  reason: DaemonSyncReason,
  locale: Locale,
  color: boolean,
): string {
  switch (reason) {
    case 'migrate-legacy':
      return neutralLine(
        t(
          locale,
          '检测到旧版后台守护 (Python), 正在迁移至原生服务 (com.iyowei.fan) · 需要管理员权限…',
          'Upgrading legacy Python daemon to native helper (com.iyowei.fan) · Administrator privileges required…',
        ),
        color,
      );
    case 'upgrade':
      return neutralLine(
        t(
          locale,
          '检测到后台守护有新版本, 正在同步 (com.iyowei.fan) · 需要管理员权限…',
          'Background daemon update available, syncing (com.iyowei.fan) · Administrator privileges required…',
        ),
        color,
      );
    case 'install':
      return neutralLine(
        t(
          locale,
          '首次启用后台守护 (com.iyowei.fan), 需要管理员权限…',
          'Setting up background daemon (com.iyowei.fan), administrator privileges required…',
        ),
        color,
      );
    case 'restart':
      return neutralLine(
        t(
          locale,
          '后台守护未运行, 正在恢复启动 (com.iyowei.fan) · 需要管理员权限…',
          'Background daemon is stopped, restarting (com.iyowei.fan) · Administrator privileges required…',
        ),
        color,
      );
  }
}

/** 净化单行错误文本中的 ANSI 转义、BiDi 与控制字符, 防恶意参数向终端注入转义序列 */
export function sanitizeErrorLine(raw: string): string {
  return sanitizeCliText(raw);
}

export function formatCliErrorLine(
  message: string,
  stderrColor: boolean,
): string {
  const safe = sanitizeErrorLine(message);
  return stderrColor ? `  ${paint('✗', '1;31', true)} ${safe}` : safe;
}

export function formatCliErrorBlock(
  message: string,
  stderrColor: boolean,
  hint?: string,
): string {
  const head = formatCliErrorLine(message, stderrColor);
  if (hint === undefined || hint === '') {
    return stderrColor ? `\n${head}\n` : head;
  }
  const safeHint = sanitizeErrorLine(hint);
  const sub = stderrColor ? hintNoteLine(safeHint, true) : `  -> ${safeHint}`;
  return stderrColor ? `\n${head}\n${sub}\n` : `${head}\n${sub}`;
}

export function resolveFanErrorHint(
  error: unknown,
  locale: Locale,
): string | undefined {
  if (!isFanError(error)) return undefined;
  if (
    (error.code === 'DAEMON_FAILED' &&
      error.details?.reason !== 'daemon_suspended') ||
    error.details?.reason === 'daemon_sync_failed'
  ) {
    return t(
      locale,
      '运行 fan persist sync 重新同步后台守护',
      "Run 'fan persist sync' to retry daemon sync",
    );
  }
  return undefined;
}

export function emitCliError(
  errFn: ((line: string) => void) | undefined,
  stderrColor: boolean,
  wantJson: boolean,
  code: string,
  message: string,
  hint?: string,
): void {
  const cleanMessage = sanitizeErrorLine(message);
  const cleanHint = hint !== undefined ? sanitizeErrorLine(hint) : undefined;
  if (wantJson) {
    const payload = JSON.stringify({
      ok: false,
      error: {
        code,
        message: cleanMessage,
        ...(cleanHint !== undefined ? { hint: cleanHint } : {}),
      },
    });
    if (errFn !== undefined) {
      errFn(payload);
    } else {
      process.stderr.write(`${payload}\n`);
    }
    return;
  }
  if (errFn !== undefined) {
    errFn(cleanMessage);
    return;
  }
  process.stderr.write(
    `${formatCliErrorBlock(cleanMessage, stderrColor, cleanHint)}\n`,
  );
}

function isZeroSpeedToken(raw: string | undefined): boolean {
  if (raw === undefined) return false;
  const cleaned = raw.trim().replace(/rpm$/i, '').trim();
  return cleaned !== '' && Number(cleaned) === 0;
}

function hasNonPathCjk(message: string, path?: string): boolean {
  const withoutPath =
    path !== undefined && path !== '' ? message.replaceAll(path, '') : message;
  return /[\u4e00-\u9fff]/.test(withoutPath);
}

function appendSpeedCliHint(
  baseMessage: string,
  details: FanErrorDetails | undefined,
  locale: Locale,
): string {
  if (details === undefined) return baseMessage;
  if (details.reason === 'relative_speed_unsupported') {
    return t(
      locale,
      `${baseMessage} (如 fan set 3000 或 fan set 60%)`,
      `${baseMessage} (e.g. 'fan set 3000' or 'fan set 60%')`,
    );
  }
  if (
    details.reason === 'speed_out_of_range' &&
    details.received !== undefined
  ) {
    const num = Number(details.received);
    const minRpm = details.minRpm ?? 0;
    const maxRpm = details.maxRpm ?? 0;
    if (!Number.isFinite(num)) return baseMessage;
    if (num > maxRpm) {
      return t(
        locale,
        `${baseMessage} (拉满最高转速请用 fan max)`,
        `${baseMessage} (use 'fan max' for full speed)`,
      );
    }
    if (num >= 1 && num <= 100 && num < minRpm) {
      return t(
        locale,
        `${baseMessage} (若想按百分比设置请加 %, 如 fan set ${details.received}%; 停转请用 fan auto)`,
        `${baseMessage} (add '%' for percent e.g. 'fan set ${details.received}%', or use 'fan auto' to spin down)`,
      );
    }
    if (num < minRpm) {
      return t(
        locale,
        `${baseMessage} (最低保底请用 fan min, 停转请用 fan auto)`,
        `${baseMessage} (use 'fan min' for minimum floor, or 'fan auto' to spin down)`,
      );
    }
  }
  if (details.reason === 'invalid_rpm' && isZeroSpeedToken(details.received)) {
    return t(
      locale,
      `${baseMessage} (停转请用 fan auto; 最低保底请用 fan min, 加 --fixed 才锁定恒速)`,
      `${baseMessage} (use 'fan auto' to spin down, or 'fan min' for minimum speed floor, add --fixed to lock constant RPM)`,
    );
  }
  return baseMessage;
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
    const base =
      locale === 'en' && d?.reason !== undefined && hasNonPathCjk(msg, d.path)
        ? (formatFanErrorFromDetails(d, 'en') ?? msg)
        : msg;
    return appendSpeedCliHint(base, d, locale);
  }

  if (error.code === 'INVALID_TEMPERATURE') {
    return locale === 'en' &&
      d?.reason !== undefined &&
      hasNonPathCjk(msg, d.path)
      ? (formatFanErrorFromDetails(d, 'en') ?? msg)
      : msg;
  }

  if (locale === 'zh') {
    return msg;
  }

  if (d?.reason !== undefined) {
    if (hasNonPathCjk(msg, d.path)) {
      return formatFanErrorFromDetails(d, 'en') ?? msg;
    }
    return msg;
  }

  switch (error.code) {
    case 'UNSUPPORTED_PLATFORM':
      return msg.includes('current:')
        ? msg
        : `macOS AppleSMC fan control is only supported on macOS (current: ${platform})`;
    case 'PERMISSION_DENIED':
      return msg.startsWith('Administrator') ||
        msg.startsWith('Refused') ||
        msg.startsWith('Daemon IPC') ||
        msg.startsWith('Permission denied')
        ? msg
        : 'Administrator privileges required (sudo authentication cancelled or denied)';
    case 'STATE_CORRUPT':
      return msg.startsWith('Corrupted') || msg.startsWith('Persisted')
        ? msg
        : `Corrupted fan state file: ${msg}`;
    case 'DAEMON_FAILED':
      return msg.startsWith('LaunchDaemon') ||
        msg.startsWith('Hardware & saved state')
        ? msg
        : `LaunchDaemon operation failed: ${formatSystemErrorDetail(msg, 'en')}`;
    default:
      return msg;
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
    'boost',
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

export const FAN_VALUE_FLAGS: ReadonlySet<string> = new Set([
  '--fan',
  ...UPDATE_VALUE_FLAGS,
  ...UNINSTALL_VALUE_FLAGS,
]);

export function resolveFanValueFlags(
  argv: readonly string[],
): ReadonlySet<string> {
  return scopeValueFlagsForSubcommand(argv, {
    rootFlags: ['--fan'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
    leadingBooleanFlags: ['--json', '-h', '--help', '-V', '--version'],
  });
}

export function hasPreDashJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string> = resolveFanValueFlags(argv),
): boolean {
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') return true;
      if (tok === '--' || !tok.startsWith('-')) continue;
    }
    if (tok === '--') return false;
    if (tok === '--json') return true;
    if (valueFlags.has(tok)) expectValue = true;
  }
  return false;
}

/**
 * `@iyowei/wake` 内部 SSH 中继纯协议构造与输出解析 (零 I/O, 严禁由 package root 公开暴露)。
 */
import { sanitizeLine } from './display.ts';
import { WakeError } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import {
  normalizeMacList,
  validateBroadcastIpv4,
  validatePort,
  validateSafeHost,
  validateTargetName,
} from './magic.ts';

const SAFE_REMOTE_TOKEN_RE = /^[a-zA-Z0-9._:@-]+$/;
const SAFE_REMOTE_BIN_PART_RE = /^[a-zA-Z0-9._/@-]+$/;

export function assertSafeRemoteToken(
  token: string,
  context: string,
  locale?: WakeLocale,
): string {
  if (!SAFE_REMOTE_TOKEN_RE.test(token)) {
    throw new WakeError(
      'RELAY_FAILED',
      loc(
        locale,
        `拒绝不安全的远程 SSH 参数 (${context}): ${token}`,
        `Refused unsafe remote SSH argument (${context}): ${token}`,
      ),
    );
  }
  return token;
}

export function assertSafeRemoteCommand(
  bin: string,
  locale?: WakeLocale,
): string {
  const trimmed = bin.trim();
  const body = trimmed.startsWith('~/') ? trimmed.slice(2) : trimmed;
  if (
    trimmed === '' ||
    body === '' ||
    trimmed.startsWith('-') ||
    trimmed.includes('..') ||
    !SAFE_REMOTE_BIN_PART_RE.test(body)
  ) {
    throw new WakeError(
      'RELAY_FAILED',
      loc(
        locale,
        `拒绝不安全的远端 wake 可执行路径: ${bin}`,
        `Refused unsafe remote wake executable path: ${bin}`,
      ),
    );
  }
  return trimmed;
}

/** 构造发往中继节点上 `wake` 的安全命令行参数列表 */
export function buildRemoteWakeArgs(options: {
  targetName?: string;
  macs?: readonly string[];
  host?: string;
  port?: number;
  broadcast?: readonly string[];
  remoteWakeBin?: string;
  locale?: WakeLocale;
}): string[] {
  const { locale } = options;
  const remoteBin = assertSafeRemoteCommand(
    options.remoteWakeBin ?? 'wake',
    locale,
  );
  const args: string[] = [remoteBin];

  if (options.macs !== undefined && options.macs.length > 0) {
    for (const mac of normalizeMacList(options.macs, locale)) {
      args.push('--mac', assertSafeRemoteToken(mac, 'mac', locale));
    }
    if (options.host !== undefined) {
      const safeHost = validateSafeHost(options.host, locale);
      args.push('--host', assertSafeRemoteToken(safeHost, 'host', locale));
    }
    if (options.port !== undefined) {
      args.push('--port', String(validatePort(options.port, 22, locale)));
    }
    for (const bcast of options.broadcast ?? []) {
      const safeBcast = validateBroadcastIpv4(bcast, locale);
      args.push(
        '--broadcast',
        assertSafeRemoteToken(safeBcast, 'broadcast', locale),
      );
    }
    args.push('--local-only', '--no-wait', '--force', '--json');
    if (locale !== undefined) args.push('--lang', locale);
  } else if (options.targetName !== undefined) {
    const safeTarget = validateTargetName(options.targetName, locale);
    args.push('--local-only', '--no-wait', '--force', '--json');
    if (locale !== undefined) args.push('--lang', locale);
    // 始终前置 `--` 防远端查表目标别名与保留子命令 (`update`/`list`/`lang` 等) 同名歧义
    args.push('--', assertSafeRemoteToken(safeTarget, 'target', locale));
  } else {
    throw new WakeError(
      'RELAY_FAILED',
      loc(
        locale,
        '中继调用缺少目标名或 MAC 地址',
        'Relay dispatch requires a target name or MAC address',
      ),
    );
  }

  return args;
}

/** 严格解析远端 `wake --json` 输出: 兼容裸 `WakeReport` 与 `{ ok: true }` 信封, 非法/失败载荷一律判失败防假阳性 */
export function parseRelayWakeOutput(
  stdout: string,
  locale?: WakeLocale,
): {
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
    const reason =
      preview !== ''
        ? loc(
            locale,
            `远端 wake 返回了无效 JSON: ${preview}`,
            `Remote wake returned invalid JSON: ${preview}`,
          )
        : loc(
            locale,
            '远端 wake 未返回合法 JSON 响应',
            'Remote wake did not return valid JSON',
          );
    return { ok: false, reason };
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return {
      ok: false,
      reason: loc(
        locale,
        '远端 wake JSON 响应格式异常 (非对象)',
        'Remote wake JSON response is not an object',
      ),
    };
  }
  const obj = parsed as {
    ok?: unknown;
    status?: unknown;
    dispatched?: unknown;
    packetsSent?: unknown;
    destinations?: unknown;
    error?: { message?: unknown };
  };
  const errMsg =
    typeof obj.error?.message === 'string'
      ? sanitizeLine(obj.error.message)
      : '';
  const isEnvelopeOk = obj.ok === true;
  const isWakeReportOk =
    obj.ok !== false &&
    ((obj.dispatched === true &&
      (obj.status === 'dispatched' || obj.status === 'woken')) ||
      obj.status === 'already-online');
  if (!isEnvelopeOk && !isWakeReportOk) {
    return {
      ok: false,
      reason:
        errMsg !== ''
          ? errMsg
          : loc(
              locale,
              '远端 wake 报告执行失败 (未返回成功唤醒状态)',
              'Remote wake reported failure (missing successful wake status)',
            ),
    };
  }
  const defaultPackets = obj.status === 'already-online' ? 0 : 1;
  const packetsSent =
    typeof obj.packetsSent === 'number' &&
    Number.isFinite(obj.packetsSent) &&
    obj.packetsSent >= 0
      ? Math.min(1_000_000, Math.floor(obj.packetsSent))
      : defaultPackets;
  const destinations = Array.isArray(obj.destinations)
    ? obj.destinations
        .filter((d): d is string => typeof d === 'string')
        .slice(0, 32)
        .map((d) => sanitizeLine(d).slice(0, 128))
    : [];
  return { ok: true, packetsSent, destinations };
}

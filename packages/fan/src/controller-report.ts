/**
 * `@iyowei/fan` 控制器状态快照拼装、风扇筛选与持久化只读探查辅助。
 */
import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import type {
  FanInfo,
  FanPersistedState,
  FanStateStore,
  FanStatusReport,
  FanTransport,
  FanWarning,
  PersistDaemonAction,
} from './types.ts';

export function invalidFanIndexError(
  fanIndex: number,
  maxIdx: number,
  locale?: FanLocale,
): FanError {
  return new FanError(
    'INVALID_FAN_INDEX',
    loc(
      locale,
      `无效的风扇编号 ${String(fanIndex)} (可用范围: 0..${String(maxIdx)})`,
      `Invalid fan index ${String(fanIndex)} (available: 0..${String(maxIdx)})`,
    ),
    { details: { reason: 'invalid_fan_index', fanIndex, maxIndex: maxIdx } },
  );
}

export function filterFans(
  fans: readonly FanInfo[],
  fanIndex: number | undefined,
  locale?: FanLocale,
): FanInfo[] {
  if (fanIndex === undefined) return [...fans];
  const found = fans.filter((fan) => fan.index === fanIndex);
  if (found.length === 0) {
    throw invalidFanIndexError(fanIndex, fans.length - 1, locale);
  }
  return found;
}

export function inspectPersisted(store: FanStateStore | undefined): {
  persisted: FanPersistedState | null;
  warning?: FanWarning;
} {
  if (store === undefined) return { persisted: null };
  try {
    return { persisted: store.read() };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return {
      persisted: null,
      warning: { code: 'STATE_CORRUPT', message },
    };
  }
}

export function buildReport(
  fans: FanInfo[],
  transport: FanTransport,
  options: {
    extraWarnings?: FanWarning[];
    persisted?: FanPersistedState | null;
    didPersist?: boolean;
    daemonAction?: PersistDaemonAction;
    daemonMigratedFromLegacy?: boolean;
    hotspotTempC?: number;
    locale?: FanLocale;
  } = {},
): FanStatusReport {
  const macsFanControlRunning = transport.isMacsFanControlRunning();
  const warnings: FanWarning[] = [...(options.extraWarnings ?? [])];
  if (macsFanControlRunning) {
    warnings.push({
      code: 'MACS_FAN_CONTROL_RUNNING',
      message: loc(
        options.locale,
        '检测到 Macs Fan Control 正在后台运行, 它可能会在数秒内覆写手动设置的 SMC 转速',
        'Macs Fan Control is running in the background and may override manual SMC speeds',
      ),
    });
  }
  const rawTemp = options.hotspotTempC ?? transport.readHotspotTempC?.();
  const hotspotTempC =
    typeof rawTemp === 'number' &&
    Number.isFinite(rawTemp) &&
    rawTemp > 0 &&
    rawTemp <= 125
      ? Math.round(rawTemp * 10) / 10
      : undefined;
  const report: FanStatusReport = {
    fans,
    ...(hotspotTempC !== undefined ? { hotspotTempC } : {}),
    macsFanControlRunning,
    warnings,
  };
  if (options.persisted !== undefined) report.persisted = options.persisted;
  if (options.didPersist !== undefined) report.didPersist = options.didPersist;
  if (options.daemonAction !== undefined)
    report.daemonAction = options.daemonAction;
  if (options.daemonMigratedFromLegacy === true)
    report.daemonMigratedFromLegacy = true;
  return report;
}

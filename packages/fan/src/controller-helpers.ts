/**
 * `@iyowei/fan` 控制器内部辅助: 目标筛选、持久化回滚、守护同步与状态快照拼装。
 */
import { FanError, isFanError } from './errors.ts';
import { isIpcUnavailableError } from './ipc.ts';
import { type FanLocale, formatSystemErrorDetail, loc } from './locale.ts';
import { mergePersistedState } from './state.ts';
import type {
  FanDaemonIpc,
  FanInfo,
  FanPersistedState,
  FanStateStore,
  FanStatusReport,
  FanTransport,
  FanWarning,
  FanWriteRequest,
  PersistDaemonAction,
  PersistedFanEntry,
} from './types.ts';

type EnsureDaemonFn = () => {
  action: PersistDaemonAction;
  migratedFromLegacy?: boolean;
};

export interface MutationDeps {
  transport: FanTransport;
  stateStore: FanStateStore | undefined;
  ensureDaemon: EnsureDaemonFn | undefined;
  daemonIpc?: FanDaemonIpc;
  locale?: FanLocale;
}

function invalidFanIndexError(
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

export function selectTargets(
  fans: readonly FanInfo[],
  fanIndex: number | undefined,
  locale?: FanLocale,
): FanInfo[] {
  if (fans.length === 0) {
    throw new FanError(
      'SMC_UNAVAILABLE',
      loc(
        locale,
        '未检测到受控风扇',
        'No controllable fans detected via AppleSMC',
      ),
      { details: { reason: 'no_fans' } },
    );
  }
  if (fanIndex === undefined) return [...fans];
  if (!Number.isInteger(fanIndex) || fanIndex < 0 || fanIndex >= fans.length) {
    throw invalidFanIndexError(fanIndex, fans.length - 1, locale);
  }
  const target = fans.find((fan) => fan.index === fanIndex);
  if (target === undefined) {
    throw new FanError(
      'INVALID_FAN_INDEX',
      loc(
        locale,
        `未找到编号为 ${String(fanIndex)} 的风扇`,
        `Fan ${String(fanIndex)} not found`,
      ),
      { details: { reason: 'fan_not_found', fanIndex } },
    );
  }
  return [target];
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

function buildRollbackRequests(targets: readonly FanInfo[]): FanWriteRequest[] {
  return targets.map((fan) =>
    fan.mode === 'auto'
      ? { kind: 'auto', fanIndex: fan.index }
      : { kind: 'manual', fanIndex: fan.index, targetRpm: fan.targetRpm },
  );
}

function extractDaemonSyncDetail(error: unknown, locale?: FanLocale): string {
  if (isFanError(error)) {
    if (error.details?.reason === 'sudo_denied') {
      return loc(
        locale,
        '管理员权限未通过或已取消',
        'administrator authentication cancelled or denied',
      );
    }
    if (error.details?.detail !== undefined && error.details.detail !== '') {
      return formatSystemErrorDetail(error.details.detail, locale);
    }
  }
  return formatSystemErrorDetail(
    error instanceof Error ? error.message : String(error),
    locale,
  );
}

function throwDaemonSyncError(error: unknown, locale?: FanLocale): never {
  const detail = extractDaemonSyncDetail(error, locale);
  const code = isFanError(error) ? error.code : 'DAEMON_FAILED';
  throw new FanError(
    code,
    loc(
      locale,
      `硬件与持久化配置已更新, 但后台守护同步失败: ${detail}`,
      `Hardware & saved state updated, but background daemon sync failed: ${detail}`,
    ),
    { cause: error, details: { reason: 'daemon_sync_failed', detail } },
  );
}

function persistWithRollback(
  store: FanStateStore,
  existing: FanPersistedState | null,
  updates: Readonly<Record<string, PersistedFanEntry>>,
  transport: FanTransport,
  targets: readonly FanInfo[],
  locale?: FanLocale,
): { persisted: FanPersistedState; didPersist: boolean } {
  try {
    const next = mergePersistedState(existing, updates);
    store.write(next);
    return { persisted: next, didPersist: true };
  } catch (error) {
    const isPermDenied =
      isFanError(error) && error.code === 'PERMISSION_DENIED';
    let rollbackNote: string;
    let rollbackStatus: 'rolled_back' | 'rollback_failed' | 'unpersisted';
    if (!isPermDenied) {
      try {
        transport.applyWrites(buildRollbackRequests(targets));
        rollbackStatus = 'rolled_back';
        rollbackNote = loc(
          locale,
          ' (已回滚硬件风扇状态)',
          ' (hardware fan state rolled back)',
        );
      } catch (rbErr) {
        const rbMsg = rbErr instanceof Error ? rbErr.message : String(rbErr);
        rollbackStatus = 'rollback_failed';
        rollbackNote = loc(
          locale,
          ` (硬件转速已改变但回滚失败: ${rbMsg})`,
          ` (hardware fan speed changed and rollback failed: ${rbMsg})`,
        );
      }
    } else {
      rollbackStatus = 'unpersisted';
      rollbackNote = loc(
        locale,
        ' (硬件转速已改变但持久化提权失败, 未写入配置)',
        ' (hardware fan speed changed but privileged persistence failed; preset not saved)',
      );
    }
    const baseMsg = error instanceof Error ? error.message : String(error);
    const code = isFanError(error) ? error.code : 'DAEMON_FAILED';
    const baseDetails = isFanError(error) ? error.details : undefined;
    throw new FanError(code, `${baseMsg}${rollbackNote}`, {
      cause: error,
      details: { ...baseDetails, rollbackStatus },
    });
  }
}

function syncDaemonSafe(
  ensureDaemon: EnsureDaemonFn | undefined,
  locale?: FanLocale,
): { action: PersistDaemonAction; migratedFromLegacy?: boolean } | undefined {
  if (ensureDaemon === undefined) return undefined;
  try {
    return ensureDaemon();
  } catch (error) {
    throwDaemonSyncError(error, locale);
  }
}

function tryPreSyncDaemon(ensureDaemon: EnsureDaemonFn | undefined): {
  action?: PersistDaemonAction;
  migratedFromLegacy?: boolean;
  error?: unknown;
} {
  if (ensureDaemon === undefined) return {};
  try {
    const synced = ensureDaemon();
    return {
      action: synced.action,
      migratedFromLegacy: synced.migratedFromLegacy,
    };
  } catch (error) {
    // 环境变量篡改特权路径必须 fail-closed 立即拒止, 绝不因守护在线而降级为告警并继续 IPC 写入系统默认状态
    if (isFanError(error) && error.details?.reason === 'untrusted_env_path') {
      throw error;
    }
    return { error };
  }
}

function tryDaemonIpcMutation(
  daemonIpc: FanDaemonIpc,
  input: {
    requests: readonly FanWriteRequest[];
    updates: Readonly<Record<string, PersistedFanEntry>>;
    shouldPersist: boolean;
    waitBeforeMutate: boolean;
  },
) {
  if (input.waitBeforeMutate) daemonIpc.waitReady(3_000);
  try {
    return daemonIpc.mutate({
      requests: input.requests,
      persist: input.shouldPersist,
      ...(input.shouldPersist ? { updates: input.updates } : {}),
    });
  } catch (error) {
    if (isIpcUnavailableError(error)) return null;
    throw error;
  }
}

export function executeMutation(
  deps: MutationDeps,
  input: {
    targets: readonly FanInfo[];
    requests: readonly FanWriteRequest[];
    updates: Readonly<Record<string, PersistedFanEntry>>;
    fanIndex: number | undefined;
    persist: boolean | undefined;
    syncDaemon: boolean;
    extraWarnings?: FanWarning[];
  },
): FanStatusReport {
  const { transport, stateStore, ensureDaemon, daemonIpc, locale } = deps;
  const shouldPersist = input.persist !== false && stateStore !== undefined;
  const warnings = [...(input.extraWarnings ?? [])];

  let preSyncedDaemonAction: PersistDaemonAction | undefined;
  let preSyncedMigrated: boolean | undefined;
  let preSyncError: unknown;
  if (daemonIpc !== undefined) {
    const inspected = shouldPersist
      ? { persisted: null }
      : inspectPersisted(stateStore);
    if (!shouldPersist && inspected.warning !== undefined) {
      warnings.push(inspected.warning);
    }
    if (input.syncDaemon && shouldPersist) {
      const pre = tryPreSyncDaemon(ensureDaemon);
      preSyncedDaemonAction = pre.action;
      preSyncedMigrated = pre.migratedFromLegacy;
      preSyncError = pre.error;
    }
    const ipcResult = tryDaemonIpcMutation(daemonIpc, {
      requests: input.requests,
      updates: input.updates,
      shouldPersist,
      waitBeforeMutate:
        preSyncedDaemonAction === 'installed' ||
        preSyncedDaemonAction === 'updated',
    });
    if (ipcResult !== null) {
      if (preSyncError !== undefined) {
        const detail = extractDaemonSyncDetail(preSyncError, locale);
        warnings.push({
          code: 'DAEMON_SYNC_FAILED',
          message: loc(
            locale,
            `后台守护暂未完成版本同步 (${detail})`,
            `Background daemon sync skipped (${detail})`,
          ),
          detail,
        });
      }
      return buildReport(
        filterFans(ipcResult.fans, input.fanIndex, locale),
        transport,
        {
          extraWarnings: warnings,
          persisted: shouldPersist
            ? (ipcResult.persisted ?? null)
            : inspected.persisted,
          didPersist: ipcResult.didPersist,
          daemonAction: preSyncedDaemonAction,
          daemonMigratedFromLegacy: preSyncedMigrated,
          hotspotTempC: ipcResult.hotspotTempC,
          locale,
        },
      );
    }
    if (isFanError(preSyncError) && preSyncError.code === 'PERMISSION_DENIED') {
      throw preSyncError;
    }
  }

  let existingState: FanPersistedState | null = null;
  if (shouldPersist) {
    try {
      existingState = stateStore.read();
    } catch (error) {
      if (
        input.fanIndex !== undefined ||
        !isFanError(error) ||
        error.code !== 'PERMISSION_DENIED'
      ) {
        throw error;
      }
    }
  }

  const updated = transport.applyWrites(input.requests);
  let persisted: FanPersistedState | null;
  let didPersist = false;
  if (shouldPersist) {
    const saved = persistWithRollback(
      stateStore,
      existingState,
      input.updates,
      transport,
      input.targets,
      locale,
    );
    persisted = saved.persisted;
    didPersist = saved.didPersist;
  } else {
    const inspected = inspectPersisted(stateStore);
    persisted = inspected.persisted;
    if (
      inspected.warning !== undefined &&
      !warnings.some((w) => w.code === inspected.warning!.code)
    ) {
      warnings.push(inspected.warning);
    }
  }

  if (preSyncError !== undefined && input.syncDaemon && shouldPersist) {
    throwDaemonSyncError(preSyncError, locale);
  }
  const postSync =
    preSyncedDaemonAction === undefined && input.syncDaemon && shouldPersist
      ? syncDaemonSafe(ensureDaemon, locale)
      : undefined;
  const daemonAction = preSyncedDaemonAction ?? postSync?.action;
  const daemonMigratedFromLegacy =
    preSyncedMigrated ?? postSync?.migratedFromLegacy;
  const driftedCheck = (postDaemonFans: readonly FanInfo[]): boolean =>
    input.requests.some((req) => {
      const fan = postDaemonFans.find((item) => item.index === req.fanIndex);
      if (fan === undefined) return false;
      if (req.kind === 'auto') return fan.mode !== 'auto';
      const entry = input.updates[String(req.fanIndex)];
      const isFloor = entry?.mode === 'manual' && entry.strategy !== 'fixed';
      if (
        isFloor &&
        fan.mode === 'manual' &&
        fan.targetRpm >= req.targetRpm - 5
      ) {
        return false;
      }
      return (
        fan.mode !== 'manual' || Math.abs(fan.targetRpm - req.targetRpm) >= 5
      );
    });
  let finalFans = updated;
  if (
    preSyncedDaemonAction === undefined &&
    (daemonAction === 'installed' || daemonAction === 'updated')
  ) {
    const postDaemonFans = transport.readFans();
    finalFans = driftedCheck(postDaemonFans)
      ? transport.applyWrites(input.requests)
      : postDaemonFans;
  }
  return buildReport(filterFans(finalFans, input.fanIndex, locale), transport, {
    extraWarnings: warnings,
    persisted,
    didPersist,
    daemonAction,
    daemonMigratedFromLegacy,
    locale,
  });
}

/**
 * `@iyowei/fan` 控制器内部辅助: 目标筛选、持久化回滚、守护同步与状态快照拼装。
 */
import {
  buildReport,
  filterFans,
  inspectPersisted,
  invalidFanIndexError,
} from './controller-report.ts';
import { FanError, isFanError } from './errors.ts';
import { isIpcUnavailableError } from './ipc.ts';
import { type FanLocale, formatSystemErrorDetail, loc } from './locale.ts';
import { assertEnvStateStoreTrusted, mergePersistedState } from './state.ts';
import {
  applyThermalBoostToRequests,
  hasPostDaemonDrift,
  planBoostThresholdAdjustments,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal.ts';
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

export { buildReport, filterFans, inspectPersisted, invalidFanIndexError };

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

function persistWithRollback(input: {
  store: FanStateStore;
  existing: FanPersistedState | null;
  updates: Readonly<Record<string, PersistedFanEntry>>;
  transport: FanTransport;
  rollbackTargets: readonly FanInfo[];
  boostTempUpdate: number | null | undefined;
  boostFullTempUpdate: number | null | undefined;
  locale?: FanLocale;
}): { persisted: FanPersistedState; didPersist: boolean } {
  const {
    store,
    existing,
    updates,
    transport,
    rollbackTargets,
    boostTempUpdate,
    boostFullTempUpdate,
    locale,
  } = input;
  try {
    const next = mergePersistedState(
      existing,
      updates,
      undefined,
      boostTempUpdate,
      boostFullTempUpdate,
      locale,
    );
    store.write(next);
    return { persisted: next, didPersist: true };
  } catch (error) {
    const isPermDenied =
      isFanError(error) && error.code === 'PERMISSION_DENIED';
    let rollbackNote: string;
    let rollbackStatus: 'rolled_back' | 'rollback_failed' | 'unpersisted';
    if (!isPermDenied && rollbackTargets.length > 0) {
      try {
        transport.applyWrites(buildRollbackRequests(rollbackTargets));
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
    } else if (!isPermDenied) {
      rollbackStatus = 'unpersisted';
      rollbackNote = '';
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
    boostTempUpdate?: number | null;
    boostFullTempUpdate?: number | null;
    shouldPersist: boolean;
    waitBeforeMutate: boolean;
  },
) {
  if (input.waitBeforeMutate) daemonIpc.waitReady(3_000);
  try {
    return daemonIpc.mutate({
      requests: input.requests,
      persist: input.shouldPersist,
      ...(input.shouldPersist && Object.keys(input.updates).length > 0
        ? { updates: input.updates }
        : {}),
      ...(input.shouldPersist && input.boostTempUpdate !== undefined
        ? { boostTempC: input.boostTempUpdate }
        : {}),
      ...(input.shouldPersist && input.boostFullTempUpdate !== undefined
        ? { boostFullTempC: input.boostFullTempUpdate }
        : {}),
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
    boostTempUpdate?: number | null;
    boostFullTempUpdate?: number | null;
    fanIndex: number | undefined;
    persist: boolean | undefined;
    syncDaemon: boolean;
    extraWarnings?: FanWarning[];
  },
): FanStatusReport {
  const { transport, stateStore, ensureDaemon, daemonIpc, locale } = deps;
  const shouldPersist = input.persist !== false && stateStore !== undefined;
  const warnings = [...(input.extraWarnings ?? [])];
  if (shouldPersist)
    assertEnvStateStoreTrusted(stateStore, {
      viaDaemonIpc: daemonIpc !== undefined,
      locale,
    });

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
      boostTempUpdate: input.boostTempUpdate,
      boostFullTempUpdate: input.boostFullTempUpdate,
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
    existingState = stateStore.read();
  }

  const nextCandidate = shouldPersist
    ? mergePersistedState(
        existingState,
        input.updates,
        undefined,
        input.boostTempUpdate,
        input.boostFullTempUpdate,
        locale,
      )
    : existingState;
  const hotspotTempC = transport.readHotspotTempC?.();
  let directRequests: FanWriteRequest[];
  if (input.requests.length > 0) {
    directRequests = shouldPersist
      ? applyThermalBoostToRequests(
          input.targets,
          input.requests,
          input.updates,
          hotspotTempC,
          resolveBoostTempC(nextCandidate),
          resolveBoostFullTempC(nextCandidate),
        )
      : [...input.requests];
  } else if (
    (input.boostTempUpdate !== undefined ||
      input.boostFullTempUpdate !== undefined) &&
    nextCandidate !== null
  ) {
    directRequests = planBoostThresholdAdjustments(
      input.targets,
      nextCandidate,
      hotspotTempC,
    );
  } else {
    directRequests = [];
  }

  const updated =
    directRequests.length > 0
      ? transport.applyWrites(directRequests)
      : [...input.targets];
  const touchedIds = new Set(directRequests.map((req) => req.fanIndex));
  const rollbackTargets = input.targets.filter((fan) =>
    touchedIds.has(fan.index),
  );
  let persisted: FanPersistedState | null;
  let didPersist = false;
  if (shouldPersist) {
    const saved = persistWithRollback({
      store: stateStore,
      existing: existingState,
      updates: input.updates,
      transport,
      rollbackTargets,
      boostTempUpdate: input.boostTempUpdate,
      boostFullTempUpdate: input.boostFullTempUpdate,
      locale,
    });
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
  let finalFans = updated;
  let latestHotspotTempC =
    directRequests.length > 0
      ? (transport.readHotspotTempC?.() ?? hotspotTempC)
      : hotspotTempC;
  if (
    directRequests.length > 0 &&
    preSyncedDaemonAction === undefined &&
    (daemonAction === 'installed' || daemonAction === 'updated')
  ) {
    const postDaemonFans = transport.readFans();
    latestHotspotTempC = transport.readHotspotTempC?.() ?? latestHotspotTempC;
    if (
      hasPostDaemonDrift({
        requests: directRequests,
        postDaemonFans,
        persisted,
        hotspotTempC: latestHotspotTempC,
      })
    ) {
      finalFans = transport.applyWrites(directRequests);
      latestHotspotTempC = transport.readHotspotTempC?.() ?? latestHotspotTempC;
    } else {
      finalFans = postDaemonFans;
    }
  }
  return buildReport(filterFans(finalFans, input.fanIndex, locale), transport, {
    extraWarnings: warnings,
    persisted,
    didPersist,
    daemonAction,
    daemonMigratedFromLegacy,
    hotspotTempC: latestHotspotTempC,
    locale,
  });
}

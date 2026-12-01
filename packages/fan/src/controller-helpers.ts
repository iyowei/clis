/**
 * `@iyowei/fan` 控制器内部辅助: 目标筛选、持久化回滚、守护同步与状态快照拼装。
 */
import { FanError, isFanError } from './errors.ts';
import { isIpcUnavailableError } from './ipc.ts';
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

export interface MutationDeps {
  transport: FanTransport;
  stateStore: FanStateStore | undefined;
  ensureDaemon: (() => { action: PersistDaemonAction }) | undefined;
  daemonIpc?: FanDaemonIpc;
}

export function selectTargets(
  fans: readonly FanInfo[],
  fanIndex: number | undefined,
): FanInfo[] {
  if (fans.length === 0) {
    throw new FanError('SMC_UNAVAILABLE', '未检测到受控风扇', {
      details: { reason: 'no_fans' },
    });
  }
  if (fanIndex === undefined) {
    return [...fans];
  }
  if (!Number.isInteger(fanIndex) || fanIndex < 0 || fanIndex >= fans.length) {
    throw new FanError(
      'INVALID_FAN_INDEX',
      `无效的风扇编号 ${String(fanIndex)} (可用范围: 0..${String(fans.length - 1)})`,
      {
        details: {
          reason: 'invalid_fan_index',
          fanIndex,
          maxIndex: fans.length - 1,
        },
      },
    );
  }
  const target = fans.find((fan) => fan.index === fanIndex);
  if (target === undefined) {
    throw new FanError(
      'INVALID_FAN_INDEX',
      `未找到编号为 ${String(fanIndex)} 的风扇`,
      { details: { reason: 'fan_not_found', fanIndex } },
    );
  }
  return [target];
}

export function filterFans(
  fans: readonly FanInfo[],
  fanIndex: number | undefined,
): FanInfo[] {
  if (fanIndex === undefined) return [...fans];
  const found = fans.filter((fan) => fan.index === fanIndex);
  if (found.length === 0) {
    throw new FanError(
      'INVALID_FAN_INDEX',
      `无效的风扇编号 ${String(fanIndex)} (可用范围: 0..${String(fans.length - 1)})`,
      {
        details: {
          reason: 'invalid_fan_index',
          fanIndex,
          maxIndex: fans.length - 1,
        },
      },
    );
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
    hotspotTempC?: number;
  } = {},
): FanStatusReport {
  const macsFanControlRunning = transport.isMacsFanControlRunning();
  const warnings: FanWarning[] = [...(options.extraWarnings ?? [])];
  if (macsFanControlRunning) {
    warnings.push({
      code: 'MACS_FAN_CONTROL_RUNNING',
      message:
        '检测到 Macs Fan Control 正在后台运行, 它可能会在数秒内覆写手动设置的 SMC 转速',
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
  if (options.persisted !== undefined) {
    report.persisted = options.persisted;
  }
  if (options.didPersist !== undefined) {
    report.didPersist = options.didPersist;
  }
  if (options.daemonAction !== undefined) {
    report.daemonAction = options.daemonAction;
  }
  return report;
}

function buildRollbackRequests(targets: readonly FanInfo[]): FanWriteRequest[] {
  return targets.map((fan) =>
    fan.mode === 'auto'
      ? { kind: 'auto', fanIndex: fan.index }
      : { kind: 'manual', fanIndex: fan.index, targetRpm: fan.targetRpm },
  );
}

function persistWithRollback(
  store: FanStateStore,
  existing: FanPersistedState | null,
  updates: Readonly<Record<string, PersistedFanEntry>>,
  transport: FanTransport,
  targets: readonly FanInfo[],
): { persisted: FanPersistedState; didPersist: boolean } {
  try {
    const next = mergePersistedState(existing, updates);
    store.write(next);
    return { persisted: next, didPersist: true };
  } catch (error) {
    const isPermDenied =
      isFanError(error) && error.code === 'PERMISSION_DENIED';
    let rollbackNote = '';
    if (!isPermDenied) {
      try {
        transport.applyWrites(buildRollbackRequests(targets));
        rollbackNote = ' (已回滚硬件风扇状态)';
      } catch (rbErr) {
        const rbMsg = rbErr instanceof Error ? rbErr.message : String(rbErr);
        rollbackNote = ` (硬件转速已改变但回滚失败: ${rbMsg})`;
      }
    } else {
      rollbackNote = ' (硬件转速已改变但持久化提权失败, 未写入配置)';
    }
    const baseMsg = error instanceof Error ? error.message : String(error);
    const code = isFanError(error) ? error.code : 'DAEMON_FAILED';
    throw new FanError(code, `${baseMsg}${rollbackNote}`, { cause: error });
  }
}

function syncDaemonSafe(
  ensureDaemon: (() => { action: PersistDaemonAction }) | undefined,
): PersistDaemonAction | undefined {
  if (ensureDaemon === undefined) return undefined;
  try {
    return ensureDaemon().action;
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    const code = isFanError(error) ? error.code : 'DAEMON_FAILED';
    throw new FanError(
      code,
      `硬件与持久化配置已更新, 但后台守护同步失败: ${msg}`,
      { cause: error },
    );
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
  if (input.waitBeforeMutate) {
    daemonIpc.waitReady(3_000);
  }
  try {
    return daemonIpc.mutate({
      requests: input.requests,
      persist: input.shouldPersist,
      ...(input.shouldPersist ? { updates: input.updates } : {}),
    });
  } catch (error) {
    if (isIpcUnavailableError(error)) {
      return null;
    }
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
  const { transport, stateStore, ensureDaemon, daemonIpc } = deps;
  const shouldPersist = input.persist !== false && stateStore !== undefined;
  const existingState = shouldPersist ? stateStore.read() : null;
  const warnings = [...(input.extraWarnings ?? [])];

  let preSyncedDaemonAction: PersistDaemonAction | undefined;
  if (daemonIpc !== undefined) {
    const inspected = shouldPersist
      ? { persisted: existingState }
      : inspectPersisted(stateStore);
    if (!shouldPersist && inspected.warning !== undefined) {
      warnings.push(inspected.warning);
    }
    if (input.syncDaemon && shouldPersist) {
      preSyncedDaemonAction = syncDaemonSafe(ensureDaemon);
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
      return buildReport(
        filterFans(ipcResult.fans, input.fanIndex),
        transport,
        {
          extraWarnings: warnings,
          persisted: shouldPersist
            ? (ipcResult.persisted ?? null)
            : inspected.persisted,
          didPersist: ipcResult.didPersist,
          daemonAction: preSyncedDaemonAction,
          hotspotTempC: ipcResult.hotspotTempC,
        },
      );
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

  const daemonAction =
    preSyncedDaemonAction ??
    (input.syncDaemon && shouldPersist
      ? syncDaemonSafe(ensureDaemon)
      : undefined);
  let finalFans = updated;
  if (
    preSyncedDaemonAction === undefined &&
    (daemonAction === 'installed' || daemonAction === 'updated')
  ) {
    const postDaemonFans = transport.readFans();
    const drifted = input.requests.some((req) => {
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
    finalFans = drifted
      ? transport.applyWrites(input.requests)
      : postDaemonFans;
  }
  return buildReport(filterFans(finalFans, input.fanIndex), transport, {
    extraWarnings: warnings,
    persisted,
    didPersist,
    daemonAction,
  });
}

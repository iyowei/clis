/**
 * `@iyowei/fan` 核心编排器 (`createFanController`):
 * 负责风扇索引校验、RPM/百分比解析与跨风扇夹逼、持久化状态自动记住/恢复、Macs Fan Control 冲突提示与底层传输委托。
 */
import {
  type MutationDeps,
  buildReport,
  executeMutation,
  inspectPersisted,
  invalidFanIndexError,
} from './controller-helpers.ts';
import { ensurePersistDaemon } from './daemon.ts';
import { FanError } from './errors.ts';
import { createMacOsDaemonIpc, isIpcUnavailableError } from './ipc.ts';
import { type FanLocale, loc } from './locale.ts';
import { createAppleSmcTransport } from './smc-apple.ts';
import { parseSpeedSpec, resolveTargetRpm } from './speed.ts';
import {
  assertEnvStateStoreTrusted,
  createMacOsFanStateStore,
  getEnvSourcedStatePath,
} from './state.ts';
import {
  MIN_BOOST_SPAN_C,
  applyThermalBoostToRequests,
  boostRangeInvalidError,
  parseBoostRangeSpec,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal.ts';
import type {
  FanController,
  FanControllerOptions,
  FanDaemonIpc,
  FanInfo,
  FanStatusReport,
  FanWarning,
  FanWriteRequest,
  ManualControlStrategy,
  MinFanOptions,
  PersistDaemonAction,
  PersistedFanEntry,
  SetBoostTempOptions,
  SetSpeedOptions,
  SpeedSpec,
  TargetFanOptions,
} from './types.ts';

function selectTargets(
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

function resolveControllerDeps(options: FanControllerOptions): MutationDeps {
  const hostPlatform = options.platform ?? process.platform;
  const locale = options.locale;
  const transport =
    options.transport ??
    createAppleSmcTransport({ platform: hostPlatform, locale });
  const isRealDarwinDefault =
    options.transport === undefined && hostPlatform === 'darwin';
  const stateStore =
    options.stateStore ??
    (isRealDarwinDefault
      ? createMacOsFanStateStore({ platform: hostPlatform, locale })
      : undefined);
  let ensureDaemon: (() => { action: PersistDaemonAction }) | undefined;
  if (options.ensureDaemon !== false) {
    if (options.ensureDaemon !== undefined) {
      ensureDaemon = options.ensureDaemon;
    } else if (isRealDarwinDefault) {
      const envStatePath =
        stateStore !== undefined
          ? getEnvSourcedStatePath(stateStore)
          : undefined;
      let stateOpt:
        | { env: NodeJS.ProcessEnv }
        | { statePath: string }
        | Record<string, never> = {};
      if (envStatePath !== undefined) {
        stateOpt = { env: { ...process.env, FAN_STATE_PATH: envStatePath } };
      } else if (stateStore !== undefined) {
        stateOpt = { statePath: stateStore.path };
      }
      ensureDaemon = () =>
        ensurePersistDaemon({
          ...stateOpt,
          platform: hostPlatform,
          locale,
        });
    }
  }
  let daemonIpc: FanDaemonIpc | undefined;
  if (options.daemonIpc !== false) {
    if (options.daemonIpc !== undefined) {
      daemonIpc = options.daemonIpc;
    } else if (isRealDarwinDefault) {
      daemonIpc = createMacOsDaemonIpc({ platform: hostPlatform, locale });
    }
  }
  return { transport, stateStore, ensureDaemon, daemonIpc, locale };
}

function buildSetPlan(
  targets: readonly FanInfo[],
  spec: SpeedSpec,
  strategy: ManualControlStrategy,
  locale: FanLocale | undefined,
): {
  warnings: FanWarning[];
  requests: FanWriteRequest[];
  updates: Record<string, PersistedFanEntry>;
} {
  if (spec.kind === 'rpm') {
    const minAllowed = Math.round(Math.min(...targets.map((f) => f.minRpm)));
    const maxAllowed = Math.round(Math.max(...targets.map((f) => f.maxRpm)));
    const roundedInput = Math.round(spec.rpm);
    if (roundedInput < minAllowed || roundedInput > maxAllowed) {
      throw new FanError(
        'INVALID_SPEED',
        loc(
          locale,
          `目标转速 ${String(roundedInput)} RPM 超出允许范围 ${String(minAllowed)}-${String(maxAllowed)}`,
          `Target speed ${String(roundedInput)} RPM is outside allowed range ${String(minAllowed)}-${String(maxAllowed)} RPM`,
        ),
        {
          details: {
            reason: 'speed_out_of_range',
            received: String(roundedInput),
            minRpm: minAllowed,
            maxRpm: maxAllowed,
          },
        },
      );
    }
  }

  const warnings: FanWarning[] = [];
  const requests: FanWriteRequest[] = [];
  const updates: Record<string, PersistedFanEntry> = {};

  for (const fan of targets) {
    const { targetRpm, clamped } = resolveTargetRpm(fan, spec);
    if (clamped) {
      const roundedTarget = String(Math.round(targetRpm));
      const roundedMin = String(Math.round(fan.minRpm));
      const roundedMax = String(Math.round(fan.maxRpm));
      warnings.push({
        code: 'FAN_CLAMPED',
        fanIndex: fan.index,
        message: loc(
          locale,
          `风扇 ${String(fan.index)} 目标转速已限幅至 ${roundedTarget} RPM (允许范围 ${roundedMin}-${roundedMax})`,
          `Fan ${String(fan.index)} target clamped to ${roundedTarget} RPM (allowed ${roundedMin}-${roundedMax})`,
        ),
      });
    }
    requests.push({ kind: 'manual', fanIndex: fan.index, targetRpm });
    updates[String(fan.index)] =
      spec.kind === 'percent'
        ? { mode: 'manual', kind: 'percent', value: spec.percent, strategy }
        : { mode: 'manual', kind: 'rpm', value: targetRpm, strategy };
  }

  return { warnings, requests, updates };
}

function applyPersistedPreset(deps: MutationDeps): FanStatusReport {
  const { transport, stateStore, daemonIpc, locale } = deps;
  const persisted = stateStore?.read() ?? null;
  const allFans = transport.readFans();
  if (persisted === null || Object.keys(persisted.fans).length === 0) {
    return buildReport(allFans, transport, { persisted, locale });
  }

  const requests: FanWriteRequest[] = [];
  for (const fan of allFans) {
    const entry = persisted.fans[String(fan.index)];
    if (entry === undefined) continue;
    if (entry.mode === 'auto') {
      requests.push({ kind: 'auto', fanIndex: fan.index });
      continue;
    }
    const spec: SpeedSpec =
      entry.kind === 'percent'
        ? { kind: 'percent', percent: entry.value }
        : { kind: 'rpm', rpm: entry.value };
    const { targetRpm } = resolveTargetRpm(fan, spec);
    requests.push({ kind: 'manual', fanIndex: fan.index, targetRpm });
  }

  if (requests.length > 0) {
    assertEnvStateStoreTrusted(stateStore, {
      viaDaemonIpc: daemonIpc !== undefined,
      locale,
    });
  }
  if (requests.length > 0 && daemonIpc !== undefined) {
    try {
      const ipcResult = daemonIpc.mutate({
        requests,
        persist: false,
        reattach: true,
      });
      return buildReport(ipcResult.fans, transport, {
        persisted,
        hotspotTempC: ipcResult.hotspotTempC,
        locale,
      });
    } catch (error) {
      if (!isIpcUnavailableError(error)) {
        throw error;
      }
    }
  }

  const hotspotTempC = transport.readHotspotTempC?.();
  const boostedRequests =
    requests.length > 0
      ? applyThermalBoostToRequests(
          allFans,
          requests,
          persisted.fans,
          hotspotTempC,
          resolveBoostTempC(persisted),
          resolveBoostFullTempC(persisted),
        )
      : [];
  const resultFans =
    boostedRequests.length > 0
      ? transport.applyWrites(boostedRequests)
      : allFans;
  const latestHotspotTempC =
    boostedRequests.length > 0
      ? (transport.readHotspotTempC?.() ?? hotspotTempC)
      : hotspotTempC;
  return buildReport(resultFans, transport, {
    persisted,
    hotspotTempC: latestHotspotTempC,
    locale,
  });
}

/** 创建风扇控制器 (macOS 默认优先经本地守护 IPC 通信并在缺席时回退直连 AppleSMC; 传自定义 `transport` 时不碰磁盘除非显式传 `stateStore`) */
export function createFanController(
  options: FanControllerOptions = {},
): FanController {
  const mutationDeps = resolveControllerDeps(options);
  const { transport, stateStore, locale } = mutationDeps;

  return {
    status(opts: TargetFanOptions = {}): FanStatusReport {
      const allFans = transport.readFans();
      const selected = selectTargets(allFans, opts.fanIndex, locale);
      const { persisted, warning } = inspectPersisted(stateStore);
      return buildReport(selected, transport, {
        extraWarnings: warning !== undefined ? [warning] : undefined,
        persisted,
        locale,
      });
    },

    set(opts: SetSpeedOptions): FanStatusReport {
      const spec = parseSpeedSpec(opts.speed, locale);
      const allFans = transport.readFans();
      const targets = selectTargets(allFans, opts.fanIndex, locale);
      const strategy: ManualControlStrategy =
        opts.fixed === true ? 'fixed' : 'floor';
      const { warnings, requests, updates } = buildSetPlan(
        targets,
        spec,
        strategy,
        locale,
      );

      return executeMutation(mutationDeps, {
        targets,
        requests,
        updates,
        fanIndex: opts.fanIndex,
        persist: opts.persist,
        syncDaemon: true,
        extraWarnings: warnings,
      });
    },

    max(opts: TargetFanOptions = {}): FanStatusReport {
      const allFans = transport.readFans();
      const targets = selectTargets(allFans, opts.fanIndex, locale);
      const requests: FanWriteRequest[] = [];
      const updates: Record<string, PersistedFanEntry> = {};

      for (const fan of targets) {
        requests.push({
          kind: 'manual',
          fanIndex: fan.index,
          targetRpm: fan.maxRpm,
        });
        updates[String(fan.index)] = {
          mode: 'manual',
          kind: 'percent',
          value: 100,
          strategy: 'fixed',
        };
      }

      return executeMutation(mutationDeps, {
        targets,
        requests,
        updates,
        fanIndex: opts.fanIndex,
        persist: opts.persist,
        syncDaemon: true,
      });
    },

    min(opts: MinFanOptions = {}): FanStatusReport {
      const allFans = transport.readFans();
      const targets = selectTargets(allFans, opts.fanIndex, locale);
      const strategy: ManualControlStrategy =
        opts.fixed === true ? 'fixed' : 'floor';
      const requests: FanWriteRequest[] = [];
      const updates: Record<string, PersistedFanEntry> = {};

      for (const fan of targets) {
        requests.push({
          kind: 'manual',
          fanIndex: fan.index,
          targetRpm: fan.minRpm,
        });
        updates[String(fan.index)] = {
          mode: 'manual',
          kind: 'percent',
          value: 0,
          strategy,
        };
      }

      return executeMutation(mutationDeps, {
        targets,
        requests,
        updates,
        fanIndex: opts.fanIndex,
        persist: opts.persist,
        syncDaemon: true,
      });
    },

    auto(opts: TargetFanOptions = {}): FanStatusReport {
      const allFans = transport.readFans();
      const targets = selectTargets(allFans, opts.fanIndex, locale);
      const requests: FanWriteRequest[] = [];
      const updates: Record<string, PersistedFanEntry> = {};

      for (const fan of targets) {
        requests.push({ kind: 'auto', fanIndex: fan.index });
        updates[String(fan.index)] = { mode: 'auto' };
      }

      return executeMutation(mutationDeps, {
        targets,
        requests,
        updates,
        fanIndex: opts.fanIndex,
        persist: opts.persist,
        syncDaemon: true,
      });
    },

    apply(): FanStatusReport {
      return applyPersistedPreset(mutationDeps);
    },

    setBoostTemp(opts: SetBoostTempOptions): FanStatusReport {
      const spec = parseBoostRangeSpec(opts.temp, opts.fullTemp, locale);
      const allFans = transport.readFans();
      selectTargets(allFans, undefined, locale);
      if (stateStore === undefined) {
        throw new FanError(
          'DAEMON_FAILED',
          loc(
            locale,
            '未配置持久化状态存储, 无法保存积极散热阈值',
            'No persisted state store configured; cannot save boost threshold',
          ),
          { details: { reason: 'daemon_failed' } },
        );
      }
      if (spec.kind === 'start') {
        assertEnvStateStoreTrusted(stateStore, {
          viaDaemonIpc: mutationDeps.daemonIpc !== undefined,
          locale,
        });
        const inspected = inspectPersisted(stateStore);
        if (inspected.warning === undefined) {
          const curFull = resolveBoostFullTempC(inspected.persisted);
          if (curFull < spec.startTempC + MIN_BOOST_SPAN_C - 1e-9) {
            throw boostRangeInvalidError(spec.startTempC, curFull, locale);
          }
        }
      }
      let boostTempUpdate: number | null;
      let boostFullTempUpdate: number | null | undefined;
      if (spec.kind === 'default') {
        boostTempUpdate = null;
        boostFullTempUpdate = null;
      } else if (spec.kind === 'range') {
        boostTempUpdate = spec.startTempC;
        boostFullTempUpdate = spec.fullTempC;
      } else {
        boostTempUpdate = spec.startTempC;
      }
      return executeMutation(mutationDeps, {
        targets: allFans,
        requests: [],
        updates: {},
        boostTempUpdate,
        boostFullTempUpdate,
        fanIndex: undefined,
        persist: true,
        syncDaemon: true,
      });
    },
  };
}

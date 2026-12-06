/**
 * `@iyowei/fan` 积极散热线性温控曲线、直连提速与守护漂移判定 (纯函数, 零 IO, 与原生 C `thermal.c` 共享统一口径)。
 */
import { resolveTargetRpm } from './speed.ts';
import {
  AUTO_RELEASE_HYSTERESIS_C,
  DEFAULT_BOOST_TEMP_C,
  MAX_BOOST_FULL_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_SPAN_C,
  MIN_BOOST_TEMP_C,
  defaultBoostFullForStart,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal-spec.ts';
import type {
  FanInfo,
  FanPersistedState,
  FanWriteRequest,
  PersistedFanEntry,
} from './types.ts';

export {
  AUTO_RELEASE_HYSTERESIS_C,
  type BoostRangeSpec,
  type BoostTempSpec,
  DEFAULT_BOOST_FULL_TEMP_C,
  DEFAULT_BOOST_SPAN_C,
  DEFAULT_BOOST_TEMP_C,
  MAX_BOOST_FULL_TEMP_C,
  MAX_BOOST_TEMP_C,
  MIN_BOOST_FULL_TEMP_C,
  MIN_BOOST_SPAN_C,
  MIN_BOOST_TEMP_C,
  TEMP_BOOST_FULL_C,
  boostRangeInvalidError,
  defaultBoostFullForStart,
  formatTempValue,
  isValidBoostFullTempC,
  isValidBoostTempC,
  normalizeBoostTempC,
  parseBoostFullTempSpec,
  parseBoostRangeSpec,
  parseBoostTempSpec,
  resolveBoostFullTempC,
  resolveBoostTempC,
} from './thermal-spec.ts';

/** 计算给定温度与起始/满速阈值下的线性积极散热目标转速 (与原生 `compute_thermal_boost_rpm` 完全等价) */
export function computeThermalBoostRpm(
  floorRpm: number,
  minRpm: number,
  maxRpm: number,
  tempC: number | undefined,
  boostStartC = DEFAULT_BOOST_TEMP_C,
  boostFullC?: number,
): number {
  const clampedFloor = Math.max(minRpm, Math.min(maxRpm, floorRpm));
  const startC = Number.isFinite(boostStartC)
    ? Math.max(MIN_BOOST_TEMP_C, Math.min(MAX_BOOST_TEMP_C, boostStartC))
    : DEFAULT_BOOST_TEMP_C;
  let fullC =
    boostFullC !== undefined && Number.isFinite(boostFullC)
      ? Math.min(MAX_BOOST_FULL_TEMP_C, boostFullC)
      : defaultBoostFullForStart(startC);
  if (fullC < startC + MIN_BOOST_SPAN_C - 1e-9) {
    fullC = startC + MIN_BOOST_SPAN_C;
  }
  if (
    tempC === undefined ||
    !Number.isFinite(tempC) ||
    maxRpm <= minRpm ||
    clampedFloor >= maxRpm
  ) {
    return Math.round(clampedFloor);
  }
  if (tempC <= startC) return Math.round(clampedFloor);
  if (tempC >= fullC) return Math.round(maxRpm);
  const ratio = (tempC - startC) / (fullC - startC);
  const thermalRpm = minRpm + ratio * (maxRpm - minRpm);
  return Math.round(Math.min(maxRpm, Math.max(thermalRpm, clampedFloor)));
}

function isFloorManagedEntry(entry: PersistedFanEntry | undefined): boolean {
  if (entry === undefined || entry.mode !== 'manual') return false;
  if (entry.strategy === 'fixed') return false;
  if (entry.kind === 'percent' && entry.value >= 100) return false;
  return true;
}

/** 直连非 IPC 路径下按当前热点温度与积极散热阈值立即提升 `auto` / `floor` 写入目标 */
export function applyThermalBoostToRequests(
  fans: readonly FanInfo[],
  requests: readonly FanWriteRequest[],
  entries: Readonly<Record<string, PersistedFanEntry>>,
  hotspotTempC: number | undefined,
  boostStartC: number,
  boostFullC?: number,
): FanWriteRequest[] {
  if (
    hotspotTempC === undefined ||
    !Number.isFinite(hotspotTempC) ||
    hotspotTempC <= boostStartC
  ) {
    return [...requests];
  }
  return requests.map((req) => {
    const fan = fans.find((item) => item.index === req.fanIndex);
    const entry = entries[String(req.fanIndex)];
    if (fan === undefined || entry === undefined) return req;
    if (entry.mode === 'auto' && req.kind === 'auto') {
      const targetRpm = computeThermalBoostRpm(
        fan.minRpm,
        fan.minRpm,
        fan.maxRpm,
        hotspotTempC,
        boostStartC,
        boostFullC,
      );
      return { kind: 'manual', fanIndex: req.fanIndex, targetRpm };
    }
    if (isFloorManagedEntry(entry) && req.kind === 'manual') {
      const boosted = computeThermalBoostRpm(
        req.targetRpm,
        fan.minRpm,
        fan.maxRpm,
        hotspotTempC,
        boostStartC,
        boostFullC,
      );
      return boosted > req.targetRpm
        ? { kind: 'manual', fanIndex: req.fanIndex, targetRpm: boosted }
        : req;
    }
    return req;
  });
}

/** 直连非 IPC 路径修改积极散热阈值后, 针对既有托管风扇生成即时硬件调速计划 */
export function planBoostThresholdAdjustments(
  fans: readonly FanInfo[],
  state: FanPersistedState,
  hotspotTempC: number | undefined,
): FanWriteRequest[] {
  if (hotspotTempC === undefined || !Number.isFinite(hotspotTempC)) return [];
  const effBoost = resolveBoostTempC(state);
  const effFull = resolveBoostFullTempC(state);
  const requests: FanWriteRequest[] = [];
  for (const fan of fans) {
    const entry = state.fans[String(fan.index)];
    if (entry === undefined) continue;
    if (entry.mode === 'auto') {
      if (hotspotTempC > effBoost) {
        const targetRpm = computeThermalBoostRpm(
          fan.minRpm,
          fan.minRpm,
          fan.maxRpm,
          hotspotTempC,
          effBoost,
          effFull,
        );
        if (fan.mode !== 'manual' || Math.abs(fan.targetRpm - targetRpm) >= 1) {
          requests.push({ kind: 'manual', fanIndex: fan.index, targetRpm });
        }
      } else if (
        fan.mode === 'manual' &&
        hotspotTempC <= effBoost - AUTO_RELEASE_HYSTERESIS_C
      ) {
        requests.push({ kind: 'auto', fanIndex: fan.index });
      } else if (fan.mode === 'manual') {
        const minTarget = Math.round(fan.minRpm);
        if (Math.abs(fan.targetRpm - minTarget) >= 1) {
          requests.push({
            kind: 'manual',
            fanIndex: fan.index,
            targetRpm: minTarget,
          });
        }
      }
      continue;
    }
    if (isFloorManagedEntry(entry) && fan.mode === 'manual') {
      const spec =
        entry.kind === 'percent'
          ? ({ kind: 'percent', percent: entry.value } as const)
          : ({ kind: 'rpm', rpm: entry.value } as const);
      const { targetRpm: baseRpm } = resolveTargetRpm(fan, spec);
      const desired = computeThermalBoostRpm(
        baseRpm,
        fan.minRpm,
        fan.maxRpm,
        hotspotTempC,
        effBoost,
        effFull,
      );
      if (Math.abs(fan.targetRpm - desired) >= 1) {
        requests.push({
          kind: 'manual',
          fanIndex: fan.index,
          targetRpm: desired,
        });
      }
    }
  }
  return requests;
}

function fanMatchesRequest(fan: FanInfo, req: FanWriteRequest): boolean {
  if (req.kind === 'auto') return fan.mode === 'auto';
  return fan.mode === 'manual' && Math.abs(fan.targetRpm - req.targetRpm) < 5;
}

/** 校验后台守护刚安装/更新启动后的风扇状态是否发生异常漂移 (放行与本次请求一致或 `auto`/`floor` 合法温控状态) */
export function hasPostDaemonDrift(input: {
  requests: readonly FanWriteRequest[];
  postDaemonFans: readonly FanInfo[];
  persisted: FanPersistedState | null;
  hotspotTempC: number | undefined;
}): boolean {
  const { requests, postDaemonFans, persisted, hotspotTempC } = input;
  const effBoost = resolveBoostTempC(persisted);
  const hasTemp = hotspotTempC !== undefined && Number.isFinite(hotspotTempC);
  const isHot = hasTemp && hotspotTempC > effBoost;
  const isAboveRelease =
    hasTemp && hotspotTempC > effBoost - AUTO_RELEASE_HYSTERESIS_C;
  return requests.some((req) => {
    const fan = postDaemonFans.find((item) => item.index === req.fanIndex);
    if (fan === undefined) return false;
    const entry = persisted?.fans[String(req.fanIndex)];
    if (entry?.mode === 'auto') {
      if (fanMatchesRequest(fan, req)) return false;
      if (isHot) {
        return !(fan.mode === 'manual' && fan.targetRpm >= fan.minRpm - 5);
      }
      if (isAboveRelease) {
        return !(
          fan.mode === 'auto' ||
          (fan.mode === 'manual' && fan.targetRpm >= fan.minRpm - 5)
        );
      }
      return fan.mode !== 'auto';
    }
    if (entry !== undefined && isFloorManagedEntry(entry)) {
      const spec =
        entry.kind === 'percent'
          ? ({ kind: 'percent', percent: entry.value } as const)
          : ({ kind: 'rpm', rpm: entry.value } as const);
      const { targetRpm: baseFloorRpm } = resolveTargetRpm(fan, spec);
      return !(fan.mode === 'manual' && fan.targetRpm >= baseFloorRpm - 5);
    }
    if (req.kind === 'auto') return fan.mode !== 'auto';
    return (
      fan.mode !== 'manual' || Math.abs(fan.targetRpm - req.targetRpm) >= 5
    );
  });
}

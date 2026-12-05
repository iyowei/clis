/**
 * `@iyowei/fan` 积极散热温控曲线与自定义阈值解析 (纯函数, 零 IO, 与原生 C `thermal.c` / `state_fs.c` 共享统一口径)。
 */
import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import { resolveTargetRpm } from './speed.ts';
import type {
  FanInfo,
  FanPersistedState,
  FanWriteRequest,
  PersistedFanEntry,
} from './types.ts';

/** 全系统默认积极散热起始阈值 (°C, 同时适用于 `auto` 与 `floor` 保底模式) */
export const DEFAULT_BOOST_TEMP_C = 45;
/** 允许配置的最低积极散热起始阈值 (°C) */
export const MIN_BOOST_TEMP_C = 30;
/** 允许配置的最高积极散热起始阈值 (°C, 严格低于 92°C 满速顶线) */
export const MAX_BOOST_TEMP_C = 85;
/** 积极散热曲线拉满最高转速 (`maxRpm`) 的芯片热点温度 (°C) */
export const TEMP_BOOST_FULL_C = 92;
/** `auto` 模式降温释放回 macOS 原生自动温控的迟滞回差 (°C) */
export const AUTO_RELEASE_HYSTERESIS_C = 3;

export type BoostTempSpec =
  { kind: 'default' } | { kind: 'temp'; tempC: number };

export function isValidBoostTempC(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= MIN_BOOST_TEMP_C &&
    value <= MAX_BOOST_TEMP_C
  );
}

export function normalizeBoostTempC(tempC: number): number {
  if (!Number.isFinite(tempC)) return DEFAULT_BOOST_TEMP_C;
  return Math.round(tempC * 10) / 10;
}

/** 解析当前生效的积极散热起始阈值 (°C; `state.json` 缺省时回落默认值 45°C) */
export function resolveBoostTempC(
  state: FanPersistedState | null | undefined,
): number {
  const raw = state?.boostTempC;
  return isValidBoostTempC(raw)
    ? normalizeBoostTempC(raw)
    : DEFAULT_BOOST_TEMP_C;
}

/** 格式化温度数值 (整数省略 `.0`, 小数保留 1 位) */
export function formatTempValue(tempC: number): string {
  const normalized = normalizeBoostTempC(tempC);
  return Number.isInteger(normalized)
    ? String(normalized)
    : normalized.toFixed(1);
}

function invalidBoostTempError(received: string, locale?: FanLocale): FanError {
  return new FanError(
    'INVALID_TEMPERATURE',
    loc(
      locale,
      `无法识别的温度阈值: ${received} (请输入 ${String(MIN_BOOST_TEMP_C)}-${String(MAX_BOOST_TEMP_C)} 之间的摄氏度数字如 55, 或 default 恢复默认 ${String(DEFAULT_BOOST_TEMP_C)}°C)`,
      `Unrecognized boost threshold: ${received} (pass ${String(MIN_BOOST_TEMP_C)}-${String(MAX_BOOST_TEMP_C)}°C like 55, or 'default' for ${String(DEFAULT_BOOST_TEMP_C)}°C)`,
    ),
    {
      details: {
        reason: 'invalid_boost_temp',
        received,
        minTempC: MIN_BOOST_TEMP_C,
        maxTempC: MAX_BOOST_TEMP_C,
      },
    },
  );
}

function boostTempOutOfRangeError(
  received: string,
  locale?: FanLocale,
): FanError {
  return new FanError(
    'INVALID_TEMPERATURE',
    loc(
      locale,
      `积极散热阈值 ${received}°C 超出允许范围 ${String(MIN_BOOST_TEMP_C)}-${String(MAX_BOOST_TEMP_C)}°C`,
      `Boost threshold ${received}°C is outside allowed range ${String(MIN_BOOST_TEMP_C)}-${String(MAX_BOOST_TEMP_C)}°C`,
    ),
    {
      details: {
        reason: 'boost_temp_out_of_range',
        received,
        minTempC: MIN_BOOST_TEMP_C,
        maxTempC: MAX_BOOST_TEMP_C,
      },
    },
  );
}

/** 解析用户输入的积极散热起始温度阈值 (如 `55`、`'55°C'`、`'55.5c'` 或 `'default'`/`'reset'`) */
export function parseBoostTempSpec(
  input: string | number,
  locale?: FanLocale,
): BoostTempSpec {
  if (typeof input === 'number') {
    if (!Number.isFinite(input)) {
      throw invalidBoostTempError(String(input), locale);
    }
    if (input < MIN_BOOST_TEMP_C || input > MAX_BOOST_TEMP_C) {
      throw boostTempOutOfRangeError(String(input), locale);
    }
    return { kind: 'temp', tempC: normalizeBoostTempC(input) };
  }

  const trimmed = input.trim();
  if (trimmed === '') {
    throw invalidBoostTempError(input, locale);
  }
  if (/^(?:default|reset)$/i.test(trimmed)) {
    return { kind: 'default' };
  }
  const match = /^([+-]?\d+(?:\.\d+)?)\s*(?:°\s*c|℃|c)?$/i.exec(trimmed);
  if (match === null) {
    throw invalidBoostTempError(trimmed, locale);
  }
  const num = Number(match[1]);
  if (!Number.isFinite(num)) {
    throw invalidBoostTempError(trimmed, locale);
  }
  if (num < MIN_BOOST_TEMP_C || num > MAX_BOOST_TEMP_C) {
    throw boostTempOutOfRangeError(match[1]!, locale);
  }
  return { kind: 'temp', tempC: normalizeBoostTempC(num) };
}

/** 计算给定温度与阈值下的积极散热目标转速 (与原生 `compute_thermal_boost_rpm` 完全等价) */
export function computeThermalBoostRpm(
  floorRpm: number,
  minRpm: number,
  maxRpm: number,
  tempC: number | undefined,
  boostStartC = DEFAULT_BOOST_TEMP_C,
): number {
  const clampedFloor = Math.max(minRpm, Math.min(maxRpm, floorRpm));
  const startC = Number.isFinite(boostStartC)
    ? Math.max(MIN_BOOST_TEMP_C, Math.min(MAX_BOOST_TEMP_C, boostStartC))
    : DEFAULT_BOOST_TEMP_C;
  if (
    tempC === undefined ||
    !Number.isFinite(tempC) ||
    maxRpm <= minRpm ||
    clampedFloor >= maxRpm
  ) {
    return Math.round(clampedFloor);
  }
  if (tempC <= startC) return Math.round(clampedFloor);
  if (tempC >= TEMP_BOOST_FULL_C) return Math.round(maxRpm);
  const x = (tempC - startC) / (TEMP_BOOST_FULL_C - startC);
  const ratio = 0.35 * x + 0.65 * (x * x);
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
      );
      return boosted > req.targetRpm
        ? { kind: 'manual', fanIndex: req.fanIndex, targetRpm: boosted }
        : req;
    }
    return req;
  });
}

/** 直连非 IPC 路径修改 `boostTempC` 后, 针对既有托管风扇生成即时硬件调速计划 */
export function planBoostThresholdAdjustments(
  fans: readonly FanInfo[],
  state: FanPersistedState,
  hotspotTempC: number | undefined,
): FanWriteRequest[] {
  if (hotspotTempC === undefined || !Number.isFinite(hotspotTempC)) return [];
  const effBoost = resolveBoostTempC(state);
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

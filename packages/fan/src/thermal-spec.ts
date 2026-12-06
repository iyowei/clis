/**
 * `@iyowei/fan` 积极散热起始/满速双阈值常量、合法性校验与参数解析 (纯函数, 零 IO, 与原生 C `state_fs.c` 共享口径)。
 */
import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import type { FanPersistedState } from './types.ts';

/** 全系统默认积极散热起始阈值 (°C, 同时适用于 `auto` 与 `floor` 保底模式) */
export const DEFAULT_BOOST_TEMP_C = 45;
/** 允许配置的最低积极散热起始阈值 (°C) */
export const MIN_BOOST_TEMP_C = 30;
/** 允许配置的最高积极散热起始阈值 (°C) */
export const MAX_BOOST_TEMP_C = 85;
/** 全系统默认积极散热满速温度阈值 (°C, 达到此温度起风扇拉满 `maxRpm`) */
export const DEFAULT_BOOST_FULL_TEMP_C = 63;
/** 允许配置的最低积极散热满速阈值 (°C) */
export const MIN_BOOST_FULL_TEMP_C = 35;
/** 允许配置的最高积极散热满速阈值 (°C) */
export const MAX_BOOST_FULL_TEMP_C = 95;
/** 满速阈值与起始阈值之间要求的最小温差跨度 (°C) */
export const MIN_BOOST_SPAN_C = 5;
/** 默认曲线跨度 (°C: `63 - 45 = 18`) */
export const DEFAULT_BOOST_SPAN_C =
  DEFAULT_BOOST_FULL_TEMP_C - DEFAULT_BOOST_TEMP_C;
/** 积极散热曲线默认满速温度别名 (向后兼容既有导出, 等于 `DEFAULT_BOOST_FULL_TEMP_C`) */
export const TEMP_BOOST_FULL_C = DEFAULT_BOOST_FULL_TEMP_C;
/** `auto` 模式降温释放回 macOS 原生自动温控的迟滞回差 (°C) */
export const AUTO_RELEASE_HYSTERESIS_C = 3;

export type BoostTempSpec =
  { kind: 'default' } | { kind: 'temp'; tempC: number };

export type BoostRangeSpec =
  | { kind: 'default' }
  | { kind: 'start'; startTempC: number }
  | { kind: 'range'; startTempC: number; fullTempC: number };

export function isValidBoostTempC(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= MIN_BOOST_TEMP_C &&
    value <= MAX_BOOST_TEMP_C
  );
}

export function isValidBoostFullTempC(value: unknown): value is number {
  return (
    typeof value === 'number' &&
    Number.isFinite(value) &&
    value >= MIN_BOOST_FULL_TEMP_C &&
    value <= MAX_BOOST_FULL_TEMP_C
  );
}

export function normalizeBoostTempC(tempC: number): number {
  if (!Number.isFinite(tempC)) return DEFAULT_BOOST_TEMP_C;
  return Math.round(tempC * 10) / 10;
}

/** 针对给定起始阈值派生默认满速温度 (兼容仅保存高 `boostTempC` 的旧版 `state.json`) */
export function defaultBoostFullForStart(startTempC: number): number {
  const eff = isValidBoostTempC(startTempC)
    ? normalizeBoostTempC(startTempC)
    : DEFAULT_BOOST_TEMP_C;
  if (eff <= DEFAULT_BOOST_FULL_TEMP_C - MIN_BOOST_SPAN_C + 1e-9) {
    return DEFAULT_BOOST_FULL_TEMP_C;
  }
  return Math.min(
    MAX_BOOST_FULL_TEMP_C,
    normalizeBoostTempC(eff + DEFAULT_BOOST_SPAN_C),
  );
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

/** 解析当前生效的积极散热满速阈值 (°C; 缺省回落默认 63°C, 旧版高起点状态自动顺延) */
export function resolveBoostFullTempC(
  state: FanPersistedState | null | undefined,
): number {
  const startC = resolveBoostTempC(state);
  const raw = state?.boostFullTempC;
  if (isValidBoostFullTempC(raw)) {
    const norm = normalizeBoostTempC(raw);
    if (norm >= startC + MIN_BOOST_SPAN_C - 1e-9) return norm;
  }
  return defaultBoostFullForStart(startC);
}

/** 格式化温度数值 (整数省略 `.0`, 小数保留 1 位) */
export function formatTempValue(tempC: number): string {
  const normalized = normalizeBoostTempC(tempC);
  return Number.isInteger(normalized)
    ? String(normalized)
    : normalized.toFixed(1);
}

function invalidTempError(
  received: string,
  minC: number,
  maxC: number,
  isFull: boolean,
  locale?: FanLocale,
): FanError {
  return new FanError(
    'INVALID_TEMPERATURE',
    loc(
      locale,
      isFull
        ? `无法识别的满速温度阈值: ${received} (允许 ${String(minC)}-${String(maxC)}°C, 如 63 或 70°C)`
        : `无法识别的温度阈值: ${received} (允许 ${String(minC)}-${String(maxC)}°C, 如 50 或 45..63, default 恢复默认)`,
      isFull
        ? `Unrecognized full-speed boost threshold: ${received} (allowed ${String(minC)}-${String(maxC)}°C, e.g. 63 or 70°C)`
        : `Unrecognized boost threshold: ${received} (allowed ${String(minC)}-${String(maxC)}°C, e.g. 50 or 45..63, or 'default')`,
    ),
    {
      details: {
        reason: 'invalid_boost_temp',
        received,
        minTempC: minC,
        maxTempC: maxC,
      },
    },
  );
}

function outOfRangeTempError(
  received: string,
  minC: number,
  maxC: number,
  isFull: boolean,
  locale?: FanLocale,
): FanError {
  return new FanError(
    'INVALID_TEMPERATURE',
    loc(
      locale,
      `${isFull ? '满速' : '积极'}散热阈值 ${received}°C 超出允许范围 ${String(minC)}-${String(maxC)}°C`,
      `${isFull ? 'Full-speed boost' : 'Boost'} threshold ${received}°C is outside allowed range ${String(minC)}-${String(maxC)}°C`,
    ),
    {
      details: {
        reason: 'boost_temp_out_of_range',
        received,
        minTempC: minC,
        maxTempC: maxC,
      },
    },
  );
}

export function boostRangeInvalidError(
  startTempC: number,
  fullTempC: number,
  locale?: FanLocale,
): FanError {
  const s = formatTempValue(startTempC);
  const f = formatTempValue(fullTempC);
  const sug = formatTempValue(defaultBoostFullForStart(startTempC));
  return new FanError(
    'INVALID_TEMPERATURE',
    loc(
      locale,
      `起始阈值 (${s}°C) 须比满速阈值 (${f}°C) 至少低 ${String(MIN_BOOST_SPAN_C)}°C, 请同时指定满速温度 (如 fan boost ${s} ${sug})`,
      `Start temp (${s}°C) must be at least ${String(MIN_BOOST_SPAN_C)}°C below full-speed temp (${f}°C); pass both, e.g. 'fan boost ${s} ${sug}'`,
    ),
    {
      details: {
        reason: 'boost_range_invalid',
        startTempC: normalizeBoostTempC(startTempC),
        fullTempC: normalizeBoostTempC(fullTempC),
        minSpanC: MIN_BOOST_SPAN_C,
      },
    },
  );
}

function parseTempInBounds(
  input: string | number,
  minC: number,
  maxC: number,
  isFull: boolean,
  locale?: FanLocale,
): number {
  if (typeof input === 'number') {
    if (!Number.isFinite(input)) {
      throw invalidTempError(String(input), minC, maxC, isFull, locale);
    }
    if (input < minC || input > maxC) {
      throw outOfRangeTempError(String(input), minC, maxC, isFull, locale);
    }
    return normalizeBoostTempC(input);
  }
  const trimmed = input.trim();
  const match = /^([+-]?\d+(?:\.\d+)?)\s*(?:°\s*c|℃|c)?$/i.exec(trimmed);
  if (match === null) {
    throw invalidTempError(
      trimmed === '' ? input : trimmed,
      minC,
      maxC,
      isFull,
      locale,
    );
  }
  const num = Number(match[1]);
  if (!Number.isFinite(num)) {
    throw invalidTempError(trimmed, minC, maxC, isFull, locale);
  }
  if (num < minC || num > maxC) {
    throw outOfRangeTempError(match[1]!, minC, maxC, isFull, locale);
  }
  return normalizeBoostTempC(num);
}

/** 解析单个起始温度阈值 (如 `50`、`'50°C'`、`'50.5c'` 或 `'default'`/`'reset'`) */
export function parseBoostTempSpec(
  input: string | number,
  locale?: FanLocale,
): BoostTempSpec {
  if (typeof input === 'string' && /^(?:default|reset)$/i.test(input.trim())) {
    return { kind: 'default' };
  }
  return {
    kind: 'temp',
    tempC: parseTempInBounds(
      input,
      MIN_BOOST_TEMP_C,
      MAX_BOOST_TEMP_C,
      false,
      locale,
    ),
  };
}

/** 解析单个满速温度阈值 (允许 `35–95°C`, 如 `63`、`'63°C'`、`'70c'`) */
export function parseBoostFullTempSpec(
  input: string | number,
  locale?: FanLocale,
): number {
  return parseTempInBounds(
    input,
    MIN_BOOST_FULL_TEMP_C,
    MAX_BOOST_FULL_TEMP_C,
    true,
    locale,
  );
}

/** 解析起始/满速温度参数: 支持 `default`/`reset`、单起始温度、`start..full` 区间或 `(start, full)` 双参数 */
export function parseBoostRangeSpec(
  temp: string | number,
  fullTemp?: string | number,
  locale?: FanLocale,
): BoostRangeSpec {
  if (typeof temp === 'string' && temp.includes('..')) {
    if (fullTemp !== undefined) {
      throw invalidTempError(
        `${temp} ${String(fullTemp)}`,
        MIN_BOOST_TEMP_C,
        MAX_BOOST_TEMP_C,
        false,
        locale,
      );
    }
    const parts = temp.trim().split('..');
    if (
      parts.length !== 2 ||
      parts[0]!.trim() === '' ||
      parts[1]!.trim() === ''
    ) {
      throw invalidTempError(
        temp.trim(),
        MIN_BOOST_TEMP_C,
        MAX_BOOST_TEMP_C,
        false,
        locale,
      );
    }
    const startTempC = parseTempInBounds(
      parts[0]!,
      MIN_BOOST_TEMP_C,
      MAX_BOOST_TEMP_C,
      false,
      locale,
    );
    const fullTempC = parseBoostFullTempSpec(parts[1]!, locale);
    if (fullTempC < startTempC + MIN_BOOST_SPAN_C - 1e-9) {
      throw boostRangeInvalidError(startTempC, fullTempC, locale);
    }
    return { kind: 'range', startTempC, fullTempC };
  }
  const spec = parseBoostTempSpec(temp, locale);
  if (spec.kind === 'default') {
    if (fullTemp !== undefined) {
      throw new FanError(
        'INVALID_TEMPERATURE',
        loc(
          locale,
          `default / reset 不可附加满速温度参数 (${String(fullTemp)}), 请直接运行 fan boost default`,
          `default / reset cannot take a second temperature (${String(fullTemp)}); run 'fan boost default' alone`,
        ),
        {
          details: {
            reason: 'invalid_boost_temp',
            received: String(fullTemp),
            minTempC: MIN_BOOST_TEMP_C,
            maxTempC: MAX_BOOST_TEMP_C,
          },
        },
      );
    }
    return { kind: 'default' };
  }
  if (fullTemp === undefined) {
    return { kind: 'start', startTempC: spec.tempC };
  }
  const fullTempC = parseBoostFullTempSpec(fullTemp, locale);
  if (fullTempC < spec.tempC + MIN_BOOST_SPAN_C - 1e-9) {
    throw boostRangeInvalidError(spec.tempC, fullTempC, locale);
  }
  return { kind: 'range', startTempC: spec.tempC, fullTempC };
}

/**
 * `@iyowei/taut-cli` 运行态采样旗标解析与收敛 (从 `cli.ts` 拆分的纯逻辑单元)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import type { TautDimension, TautRuntimeOptions } from '@iyowei/taut';

export const RUNTIME_VALUE_FLAGS: readonly string[] = [
  '--runtime-pid',
  '--runtime-cmd',
  '--runtime-arg',
  '--runtime-window-ms',
  '--runtime-interval-ms',
  '--runtime-max-rss-mb',
  '--runtime-max-anon-mb',
  '--runtime-max-cpu-pct',
  '--runtime-max-growth-mb',
];

export interface MutableRuntimeOptions {
  pid?: number;
  command?: string;
  args?: string[];
  sampleWindowMs?: number;
  sampleIntervalMs?: number;
  maxRssMb?: number;
  maxAnonMb?: number;
  maxCpuPct?: number;
  maxGrowthMb?: number;
}

export interface RuntimeParseState {
  readonly cfg: MutableRuntimeOptions;
  hasFlag: boolean;
}

function parseRuntimeNumber(
  flag: string,
  rawVal: string,
  integer: boolean,
  locale: Locale,
): number | string {
  const n = Number(rawVal);
  if (
    rawVal.trim() === '' ||
    !Number.isFinite(n) ||
    n <= 0 ||
    (integer && !Number.isInteger(n))
  ) {
    return t(
      locale,
      `${flag} 需要${integer ? '正整数' : '正数'}参数, 实际: ${rawVal}`,
      `${flag} requires a ${integer ? 'positive integer' : 'positive number'}, got: ${rawVal}`,
    );
  }
  return n;
}

function assignNumericFlag(
  cfg: MutableRuntimeOptions,
  flag: string,
  value: number,
): void {
  if (flag === '--runtime-pid') cfg.pid = value;
  else if (flag === '--runtime-window-ms') cfg.sampleWindowMs = value;
  else if (flag === '--runtime-interval-ms') cfg.sampleIntervalMs = value;
  else if (flag === '--runtime-max-rss-mb') cfg.maxRssMb = value;
  else if (flag === '--runtime-max-anon-mb') cfg.maxAnonMb = value;
  else if (flag === '--runtime-max-cpu-pct') cfg.maxCpuPct = value;
  else if (flag === '--runtime-max-growth-mb') cfg.maxGrowthMb = value;
}

function resolveFlagValue(
  arg: string,
  flagName: string,
  eqIdx: number,
  clean: readonly string[],
  index: number,
): {
  readonly value?: string;
  readonly nextIndex: number;
  readonly missing?: boolean;
} {
  if (eqIdx !== -1) {
    return { value: arg.slice(eqIdx + 1), nextIndex: index };
  }
  const value = clean[index + 1];
  if (
    value === undefined ||
    value.length === 0 ||
    (value.startsWith('-') && flagName !== '--runtime-arg')
  ) {
    return { nextIndex: index, missing: true };
  }
  return { value, nextIndex: index + 1 };
}

export function tryParseRuntimeFlag(
  arg: string,
  clean: readonly string[],
  index: number,
  locale: Locale,
  state: RuntimeParseState,
): {
  readonly matched: boolean;
  readonly nextIndex: number;
  readonly error?: string;
} {
  const eqIdx = arg.indexOf('=');
  const flagName = eqIdx === -1 ? arg : arg.slice(0, eqIdx);
  if (!RUNTIME_VALUE_FLAGS.includes(flagName)) {
    return { matched: false, nextIndex: index };
  }
  const resolved = resolveFlagValue(arg, flagName, eqIdx, clean, index);
  if (
    resolved.missing === true ||
    resolved.value === undefined ||
    resolved.value === ''
  ) {
    return {
      matched: true,
      nextIndex: index,
      error: t(
        locale,
        `${flagName} 缺少参数值`,
        `${flagName} requires a value`,
      ),
    };
  }
  state.hasFlag = true;
  if (flagName === '--runtime-arg') {
    state.cfg.args ??= [];
    state.cfg.args.push(resolved.value);
    return { matched: true, nextIndex: resolved.nextIndex };
  }
  if (flagName === '--runtime-cmd') {
    state.cfg.command = resolved.value;
    return { matched: true, nextIndex: resolved.nextIndex };
  }
  const parsedNum = parseRuntimeNumber(
    flagName,
    resolved.value,
    flagName === '--runtime-pid',
    locale,
  );
  if (typeof parsedNum === 'string') {
    return { matched: true, nextIndex: index, error: parsedNum };
  }
  assignNumericFlag(state.cfg, flagName, parsedNum);
  return { matched: true, nextIndex: resolved.nextIndex };
}

export function finalizeRuntimeOptions(
  state: RuntimeParseState,
  only: readonly TautDimension[] | undefined,
  locale: Locale,
): { readonly runtime?: TautRuntimeOptions; readonly error?: string } {
  const cfg = state.cfg;
  const hasTarget = cfg.pid !== undefined || cfg.command !== undefined;
  if (state.hasFlag && !hasTarget) {
    return {
      error: t(
        locale,
        '运行态采样需要 --runtime-pid <pid> 或 --runtime-cmd <cmd>',
        'Runtime sampling requires --runtime-pid <pid> or --runtime-cmd <cmd>',
      ),
    };
  }
  const needsTarget =
    hasTarget || (only !== undefined && only.includes('runtime'));
  if (needsTarget && !hasTarget) {
    return {
      error: t(
        locale,
        '--only runtime 需要 --runtime-pid <pid> 或 --runtime-cmd <cmd>',
        '--only runtime requires --runtime-pid <pid> or --runtime-cmd <cmd>',
      ),
    };
  }
  if (!hasTarget) return {};
  const runtime: TautRuntimeOptions = {
    ...(cfg.pid !== undefined ? { pid: cfg.pid } : {}),
    ...(cfg.command !== undefined ? { command: cfg.command } : {}),
    ...(cfg.args !== undefined && cfg.args.length > 0
      ? { args: cfg.args }
      : {}),
    ...(cfg.sampleWindowMs !== undefined
      ? { sampleWindowMs: cfg.sampleWindowMs }
      : {}),
    ...(cfg.sampleIntervalMs !== undefined
      ? { sampleIntervalMs: cfg.sampleIntervalMs }
      : {}),
    ...(cfg.maxRssMb !== undefined ? { maxRssMb: cfg.maxRssMb } : {}),
    ...(cfg.maxAnonMb !== undefined ? { maxAnonMb: cfg.maxAnonMb } : {}),
    ...(cfg.maxCpuPct !== undefined ? { maxCpuPct: cfg.maxCpuPct } : {}),
    ...(cfg.maxGrowthMb !== undefined ? { maxGrowthMb: cfg.maxGrowthMb } : {}),
  };
  return { runtime };
}

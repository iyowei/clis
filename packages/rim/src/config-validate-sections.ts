/**
 * `rim` 配置子节校验器 (`config-validate-sections.ts`):
 * 校验 bridge / local / budgets / waivers / http / smoke / proto / sec / quality / load 各子节。
 */
import { RimError } from './errors.ts';
import { type RimLocale, rimT } from './locale.ts';
import type { BridgeConfig } from './types.ts';

const SMOKE_ACTIONS = new Set([
  'viewport',
  'navigate',
  'waitUntil',
  'click',
  'setValue',
  'assert',
]);
const BRIDGE_TYPES = new Set(['auto', 'static', 'module', 'command']);
const EXPORT_KINDS = new Set(['auto', 'fetch', 'factory', 'server']);
const ENCODING_VALUES = new Set(['br', 'gzip', 'any']);
const HTTP_METHODS = new Set(['GET', 'HEAD']);
const PROBE_IDS = new Set(['proto', 'sec', 'perf', 'quality', 'load']);

export const THRESHOLD_BOUNDS: ReadonlyArray<
  readonly [string, number, number]
> = [
  ['performance', 0, 100],
  ['accessibility', 0, 100],
  ['bestPractices', 0, 100],
  ['seo', 0, 100],
  ['minPerf', 0, 100],
  ['minA11y', 0, 100],
  ['minBp', 0, 100],
  ['minSeo', 0, 100],
  ['maxLongTasks', 0, 1000],
  ['maxTbtMs', 0, 60_000],
  ['maxCls', 0, 10],
];

export function failCfg(locale: RimLocale, zh: string, en: string): never {
  throw new RimError('CONFIG_INVALID', rimT(locale, zh, en));
}

export function isPlainObject(
  value: unknown,
): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

export function assertObj(
  value: unknown,
  field: string,
  locale: RimLocale,
): Record<string, unknown> {
  if (!isPlainObject(value)) {
    failCfg(
      locale,
      `配置字段 ${field} 须为对象`,
      `Config field ${field} must be an object`,
    );
  }
  return value;
}

export function assertBounded(
  value: unknown,
  field: string,
  min: number,
  max: number,
  locale: RimLocale,
): number {
  if (
    typeof value !== 'number' ||
    !Number.isFinite(value) ||
    value < min ||
    value > max
  ) {
    failCfg(
      locale,
      `配置字段 ${field} 须为 [${min}, ${max}] 范围内的有限数值`,
      `Config field ${field} must be a finite number within [${min}, ${max}]`,
    );
  }
  return value;
}

export function assertOptBounded(
  v: unknown,
  field: string,
  min: number,
  max: number,
  locale: RimLocale,
): void {
  if (v !== undefined) assertBounded(v, field, min, max, locale);
}

export function assertOptBoundedInt(
  v: unknown,
  field: string,
  min: number,
  max: number,
  locale: RimLocale,
): void {
  if (v === undefined) return;
  const num = assertBounded(v, field, min, max, locale);
  if (!Number.isInteger(num)) {
    failCfg(
      locale,
      `配置字段 ${field} 须为 [${min}, ${max}] 范围内的整数`,
      `Config field ${field} must be an integer within [${min}, ${max}]`,
    );
  }
}

export function assertOptBool(
  v: unknown,
  field: string,
  locale: RimLocale,
): void {
  if (v !== undefined && typeof v !== 'boolean') {
    failCfg(
      locale,
      `配置字段 ${field} 须为布尔值`,
      `Config field ${field} must be a boolean`,
    );
  }
}

export function assertStr(
  v: unknown,
  field: string,
  locale: RimLocale,
  required: boolean,
  nonEmpty = false,
): void {
  if (!required && v === undefined) return;
  if (typeof v !== 'string' || (nonEmpty && v.trim() === '')) {
    failCfg(
      locale,
      `配置字段 ${field} 须为${nonEmpty ? '非空' : ''}字符串`,
      `Config field ${field} must be a${nonEmpty ? ' non-empty' : ''} string`,
    );
  }
}

export function assertOptStrArray(
  v: unknown,
  field: string,
  locale: RimLocale,
): void {
  if (v === undefined) return;
  if (
    !Array.isArray(v) ||
    v.some((x) => typeof x !== 'string' || x.trim() === '')
  ) {
    failCfg(
      locale,
      `配置字段 ${field} 须为非空字符串数组`,
      `Config field ${field} must be an array of non-empty strings`,
    );
  }
}

export function assertOptEnum(
  v: unknown,
  allowed: ReadonlySet<string>,
  field: string,
  locale: RimLocale,
): void {
  if (v === undefined) return;
  if (typeof v !== 'string' || !allowed.has(v)) {
    const list = [...allowed].join(' | ');
    failCfg(
      locale,
      `非法 ${field}: ${String(v)} (仅支持 ${list})`,
      `Invalid ${field}: ${String(v)} (expected ${list})`,
    );
  }
}

export function validateBridge(
  raw: unknown,
  locale: RimLocale,
  prefix = 'bridge',
): BridgeConfig | undefined {
  if (raw === undefined) return undefined;
  const obj = assertObj(raw, prefix, locale);
  if (typeof obj.type !== 'string' || !BRIDGE_TYPES.has(obj.type)) {
    failCfg(
      locale,
      `非法 ${prefix}.type: ${String(obj.type)} (仅支持 auto | static | module | command)`,
      `Invalid ${prefix}.type: ${String(obj.type)} (expected auto | static | module | command)`,
    );
  }
  assertOptEnum(obj.exportKind, EXPORT_KINDS, `${prefix}.exportKind`, locale);
  assertOptBounded(
    obj.readyTimeoutMs,
    `${prefix}.readyTimeoutMs`,
    500,
    300_000,
    locale,
  );
  assertOptBool(obj.spaFallback, `${prefix}.spaFallback`, locale);
  for (const k of [
    'dir',
    'entry',
    'export',
    'beforeStart',
    'command',
    'requireFilesHint',
  ]) {
    assertStr(obj[k], `${prefix}.${k}`, locale, false, true);
  }
  for (const k of ['basePath', 'readyPath']) {
    assertStr(obj[k], `${prefix}.${k}`, locale, false, false);
  }
  assertOptStrArray(obj.requireFiles, `${prefix}.requireFiles`, locale);
  assertOptStrArray(obj.argv, `${prefix}.argv`, locale);
  if (obj.env !== undefined) {
    const envObj = assertObj(obj.env, `${prefix}.env`, locale);
    for (const [k, v] of Object.entries(envObj)) {
      assertStr(v, `${prefix}.env.${k}`, locale, true);
    }
  }
  return obj as unknown as BridgeConfig;
}

export function validateLocalConfig(raw: unknown, locale: RimLocale): void {
  if (raw === undefined) return;
  const obj = assertObj(raw, 'local', locale);
  assertOptStrArray(obj.requireFiles, 'local.requireFiles', locale);
  assertStr(
    obj.requireFilesHint,
    'local.requireFilesHint',
    locale,
    false,
    true,
  );
  assertOptStrArray(obj.startCommand, 'local.startCommand', locale);
  if (obj.port !== undefined && obj.port !== 'auto') {
    assertBounded(obj.port, 'local.port', 1, 65_535, locale);
  }
  assertStr(obj.healthPath, 'local.healthPath', locale, false);
  assertOptBounded(
    obj.startupTimeoutMs,
    'local.startupTimeoutMs',
    500,
    300_000,
    locale,
  );
  if (obj.env !== undefined) {
    const envObj = assertObj(obj.env, 'local.env', locale);
    for (const [k, v] of Object.entries(envObj)) {
      assertStr(v, `local.env.${k}`, locale, true);
    }
  }
  validateBridge(obj.bridge, locale, 'local.bridge');
}

export function validateBudgets(raw: unknown, locale: RimLocale): void {
  if (raw === undefined) return;
  const obj = assertObj(raw, 'budgets', locale);
  assertOptBounded(
    obj.htmlBrBytes,
    'budgets.htmlBrBytes',
    1,
    10_000_000,
    locale,
  );
  assertOptBounded(
    obj.totalCriticalBrBytes,
    'budgets.totalCriticalBrBytes',
    1,
    50_000_000,
    locale,
  );
  if (obj.lighthouse !== undefined) {
    const lh = assertObj(obj.lighthouse, 'budgets.lighthouse', locale);
    for (const [k, min, max] of THRESHOLD_BOUNDS) {
      assertOptBounded(lh[k], `budgets.lighthouse.${k}`, min, max, locale);
    }
  }
}

export function validateWaivers(raw: unknown, locale: RimLocale): void {
  if (raw === undefined) return;
  if (!Array.isArray(raw)) {
    failCfg(
      locale,
      '配置字段 waivers 须为数组',
      'Config field waivers must be an array',
    );
  }
  for (let i = 0; i < raw.length; i += 1) {
    const w = assertObj(raw[i], `waivers[${i}]`, locale);
    assertStr(w.ruleId, `waivers[${i}].ruleId`, locale, true, true);
    assertStr(w.reason, `waivers[${i}].reason`, locale, true, true);
    assertOptEnum(w.probe, PROBE_IDS, `waivers[${i}].probe`, locale);
  }
}

export function validateHttpConfig(raw: unknown, locale: RimLocale): void {
  if (raw === undefined) return;
  const obj = assertObj(raw, 'http', locale);
  assertOptBool(obj.enabled, 'http.enabled', locale);
  assertOptBounded(obj.maxTtfbMs, 'http.maxTtfbMs', 1, 120_000, locale);
  assertOptEnum(
    obj.requireEncoding,
    ENCODING_VALUES,
    'http.requireEncoding',
    locale,
  );
  assertOptStrArray(
    obj.requireSecurityHeaders,
    'http.requireSecurityHeaders',
    locale,
  );
  assertOptStrArray(
    obj.warnSecurityHeaders,
    'http.warnSecurityHeaders',
    locale,
  );
  if (obj.routes === undefined) return;
  if (!Array.isArray(obj.routes)) {
    failCfg(
      locale,
      '配置字段 http.routes 须为数组',
      'Config field http.routes must be an array',
    );
  }
  for (let i = 0; i < obj.routes.length; i += 1) {
    const route = obj.routes[i];
    const p = `http.routes[${i}]`;
    if (!isPlainObject(route) || typeof route.path !== 'string') {
      failCfg(
        locale,
        `配置字段 ${p} 须为含字符串 path 的对象`,
        `Config field ${p} must be an object with a string path`,
      );
    }
    assertOptEnum(route.method, HTTP_METHODS, `${p}.method`, locale);
    assertOptBounded(route.expectStatus, `${p}.expectStatus`, 100, 599, locale);
    assertOptEnum(
      route.expectEncoding,
      ENCODING_VALUES,
      `${p}.expectEncoding`,
      locale,
    );
    assertOptStrArray(route.requireHeaders, `${p}.requireHeaders`, locale);
    assertOptBounded(route.maxTtfbMs, `${p}.maxTtfbMs`, 1, 120_000, locale);
    // 与 security.ts 的 MAX_WIRE_BODY_BYTES 保持一致 (4 MiB 上限)
    assertOptBounded(
      route.maxWireBytes,
      `${p}.maxWireBytes`,
      1,
      4 * 1024 * 1024,
      locale,
    );
  }
}

function validateSmokeStep(
  step: Record<string, unknown>,
  index: number,
  locale: RimLocale,
): void {
  const p = `smoke.steps[${index}]`;
  assertStr(step.label, `${p}.label`, locale, false);
  if (step.action === 'viewport') {
    assertBounded(step.width, `${p}.width`, 100, 7680, locale);
    assertBounded(step.height, `${p}.height`, 100, 4320, locale);
    assertOptBool(step.mobile, `${p}.mobile`, locale);
    assertOptBounded(
      step.deviceScaleFactor,
      `${p}.deviceScaleFactor`,
      0.5,
      8,
      locale,
    );
  } else if (step.action === 'navigate') {
    assertStr(step.path, `${p}.path`, locale, true, true);
  } else if (step.action === 'waitUntil') {
    assertStr(step.expr, `${p}.expr`, locale, true, true);
    assertOptBounded(step.timeoutMs, `${p}.timeoutMs`, 100, 300_000, locale);
  } else if (step.action === 'click') {
    assertStr(step.selector, `${p}.selector`, locale, true, true);
  } else if (step.action === 'setValue') {
    assertStr(step.selector, `${p}.selector`, locale, true, true);
    assertStr(step.value, `${p}.value`, locale, true);
    if (
      step.event !== undefined &&
      step.event !== 'input' &&
      step.event !== 'change'
    ) {
      failCfg(
        locale,
        `配置字段 ${p}.event 仅支持 input | change`,
        `Config field ${p}.event must be input or change`,
      );
    }
  } else if (step.action === 'assert') {
    assertStr(step.expr, `${p}.expr`, locale, true, true);
    const t = typeof step.expected;
    if (
      step.expected !== undefined &&
      t !== 'string' &&
      t !== 'number' &&
      t !== 'boolean'
    ) {
      failCfg(
        locale,
        `配置字段 ${p}.expected 须为 string / number / boolean`,
        `Config field ${p}.expected must be a string, number, or boolean`,
      );
    }
    assertStr(step.includes, `${p}.includes`, locale, false);
  }
}

export function validateSmokeConfig(raw: unknown, locale: RimLocale): void {
  if (raw === undefined) return;
  const obj = assertObj(raw, 'smoke', locale);
  for (const k of [
    'enabled',
    'failOnConsoleError',
    'failOnPageError',
    'failOnRequestError',
  ]) {
    assertOptBool(obj[k], `smoke.${k}`, locale);
  }
  assertOptBounded(
    obj.waitReadyTimeoutMs,
    'smoke.waitReadyTimeoutMs',
    100,
    300_000,
    locale,
  );
  assertOptStrArray(obj.ignoreRequestPaths, 'smoke.ignoreRequestPaths', locale);
  assertOptStrArray(obj.argv, 'smoke.argv', locale);
  if (obj.viewport !== undefined) {
    const vp = assertObj(obj.viewport, 'smoke.viewport', locale);
    assertBounded(vp.width, 'smoke.viewport.width', 100, 7680, locale);
    assertBounded(vp.height, 'smoke.viewport.height', 100, 4320, locale);
    assertOptBool(vp.mobile, 'smoke.viewport.mobile', locale);
  }
  if (obj.steps === undefined) return;
  if (!Array.isArray(obj.steps)) {
    failCfg(
      locale,
      '配置字段 smoke.steps 须为数组',
      'Config field smoke.steps must be an array',
    );
  }
  for (let i = 0; i < obj.steps.length; i += 1) {
    const step = obj.steps[i];
    if (
      !isPlainObject(step) ||
      typeof step.action !== 'string' ||
      !SMOKE_ACTIONS.has(step.action)
    ) {
      failCfg(
        locale,
        '配置字段 smoke.steps 包含非法 action',
        'Config field smoke.steps contains an invalid action',
      );
    }
    validateSmokeStep(step, i, locale);
  }
}

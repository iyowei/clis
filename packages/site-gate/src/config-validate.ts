/**
 * `site-gate` 配置结构校验与原型污染防护 (`config-validate.ts`)。
 */
import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import type {
  BridgeConfig,
  LighthousePreset,
  SiteGateConfig,
} from './types.ts';

const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);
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
const THRESHOLD_BOUNDS: ReadonlyArray<readonly [string, number, number]> = [
  ['performance', 0, 100],
  ['accessibility', 0, 100],
  ['bestPractices', 0, 100],
  ['seo', 0, 100],
  ['maxLongTasks', 0, 1000],
  ['maxTbtMs', 0, 60_000],
  ['maxCls', 0, 10],
];

function failCfg(locale: SiteGateLocale, zh: string, en: string): never {
  throw new SiteGateError('CONFIG_INVALID', sgT(locale, zh, en));
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function assertObj(
  value: unknown,
  field: string,
  locale: SiteGateLocale,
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

function assertNoForbiddenKeys(
  value: unknown,
  locale: SiteGateLocale,
  depth = 0,
): void {
  if (depth > 16 || value === null || typeof value !== 'object') return;
  if (Array.isArray(value)) {
    for (const item of value) assertNoForbiddenKeys(item, locale, depth + 1);
    return;
  }
  for (const key of Object.keys(value)) {
    if (FORBIDDEN_KEYS.has(key)) {
      failCfg(
        locale,
        `配置文件包含禁止键名: ${key}`,
        `Configuration contains forbidden key: ${key}`,
      );
    }
    assertNoForbiddenKeys(
      (value as Record<string, unknown>)[key],
      locale,
      depth + 1,
    );
  }
}

function assertBounded(
  value: unknown,
  field: string,
  min: number,
  max: number,
  locale: SiteGateLocale,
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

function assertOptBounded(
  v: unknown,
  field: string,
  min: number,
  max: number,
  locale: SiteGateLocale,
): void {
  if (v !== undefined) assertBounded(v, field, min, max, locale);
}

function assertOptBool(
  v: unknown,
  field: string,
  locale: SiteGateLocale,
): void {
  if (v !== undefined && typeof v !== 'boolean') {
    failCfg(
      locale,
      `配置字段 ${field} 须为布尔值`,
      `Config field ${field} must be a boolean`,
    );
  }
}

function assertStr(
  v: unknown,
  field: string,
  locale: SiteGateLocale,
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

function assertOptStrArray(
  v: unknown,
  field: string,
  locale: SiteGateLocale,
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

function assertOptEnum(
  v: unknown,
  allowed: ReadonlySet<string>,
  field: string,
  locale: SiteGateLocale,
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

function validatePresets(
  raw: unknown,
  locale: SiteGateLocale,
): readonly LighthousePreset[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw) || raw.length === 0) {
    failCfg(
      locale,
      '配置字段 presets 须为非空数组 (元素仅限 mobile / desktop)',
      'Config field presets must be a non-empty array of mobile / desktop',
    );
  }
  const out: LighthousePreset[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (item !== 'mobile' && item !== 'desktop') {
      failCfg(
        locale,
        `非法 preset 值: ${String(item)} (仅支持 mobile | desktop)`,
        `Invalid preset value: ${String(item)} (expected mobile | desktop)`,
      );
    }
    if (!seen.has(item)) {
      seen.add(item);
      out.push(item);
    }
  }
  return out;
}

function validateBridge(
  raw: unknown,
  locale: SiteGateLocale,
): BridgeConfig | undefined {
  if (raw === undefined) return undefined;
  const obj = assertObj(raw, 'bridge', locale);
  if (typeof obj.type !== 'string' || !BRIDGE_TYPES.has(obj.type)) {
    failCfg(
      locale,
      `非法 bridge.type: ${String(obj.type)} (仅支持 auto | static | module | command)`,
      `Invalid bridge.type: ${String(obj.type)} (expected auto | static | module | command)`,
    );
  }
  assertOptEnum(obj.exportKind, EXPORT_KINDS, 'bridge.exportKind', locale);
  assertOptBounded(
    obj.readyTimeoutMs,
    'bridge.readyTimeoutMs',
    500,
    300_000,
    locale,
  );
  assertOptBool(obj.spaFallback, 'bridge.spaFallback', locale);
  for (const k of ['dir', 'entry', 'export', 'beforeStart', 'command']) {
    assertStr(obj[k], `bridge.${k}`, locale, false, true);
  }
  for (const k of ['basePath', 'readyPath']) {
    assertStr(obj[k], `bridge.${k}`, locale, false, false);
  }
  assertOptStrArray(obj.requireFiles, 'bridge.requireFiles', locale);
  assertOptStrArray(obj.argv, 'bridge.argv', locale);
  if (obj.env !== undefined) {
    const envObj = assertObj(obj.env, 'bridge.env', locale);
    for (const [k, v] of Object.entries(envObj))
      assertStr(v, `bridge.env.${k}`, locale, true);
  }
  return obj as unknown as BridgeConfig;
}

function validateHttpConfig(raw: unknown, locale: SiteGateLocale): void {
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
  }
}

function validateSmokeStep(
  step: Record<string, unknown>,
  index: number,
  locale: SiteGateLocale,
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

function validateSmokeConfig(raw: unknown, locale: SiteGateLocale): void {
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

/** 校验并归一化原始配置对象 (纯函数) */
export function validateSiteGateConfig(
  raw: unknown,
  locale: SiteGateLocale = 'zh',
): SiteGateConfig {
  if (!isPlainObject(raw)) {
    failCfg(
      locale,
      '配置根必须是 JSON 对象',
      'Configuration root must be a JSON object',
    );
  }
  assertNoForbiddenKeys(raw, locale);
  if (raw.schemaVersion !== undefined && raw.schemaVersion !== 1) {
    failCfg(
      locale,
      `不受支持的 schemaVersion: ${String(raw.schemaVersion)} (期望 1)`,
      `Unsupported schemaVersion: ${String(raw.schemaVersion)} (expected 1)`,
    );
  }
  assertStr(raw.url, 'url', locale, false, true);
  assertStr(raw.path, 'path', locale, false);
  for (const k of ['strict', 'coldGpu', 'writeReports'])
    assertOptBool(raw[k], k, locale);

  const presets = validatePresets(raw.presets, locale);
  const bridge = validateBridge(raw.bridge, locale);
  validateHttpConfig(raw.http, locale);
  validateSmokeConfig(raw.smoke, locale);

  if (raw.thresholds !== undefined) {
    const th = assertObj(raw.thresholds, 'thresholds', locale);
    for (const [k, min, max] of THRESHOLD_BOUNDS) {
      assertOptBounded(th[k], `thresholds.${k}`, min, max, locale);
    }
  }
  if (raw.cpuSlowdown !== undefined && raw.cpuSlowdown !== null) {
    assertBounded(raw.cpuSlowdown, 'cpuSlowdown', 0.5, 20, locale);
  }
  assertOptBounded(raw.timeoutMs, 'timeoutMs', 1000, 600_000, locale);
  if (
    raw.outDir !== undefined &&
    (typeof raw.outDir !== 'string' ||
      raw.outDir.trim() === '' ||
      /[\0\r\n]/.test(raw.outDir))
  ) {
    failCfg(locale, '配置字段 outDir 无效', 'Config field outDir is invalid');
  }
  assertOptStrArray(raw.strictAllowSkip, 'strictAllowSkip', locale);

  return {
    ...(raw as SiteGateConfig),
    ...(presets !== undefined ? { presets } : {}),
    ...(bridge !== undefined ? { bridge } : {}),
  };
}

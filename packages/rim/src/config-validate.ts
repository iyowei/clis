/**
 * `rim` 配置结构校验与原型污染防护 (`config-validate.ts`)。
 */
import {
  THRESHOLD_BOUNDS,
  assertBounded,
  assertObj,
  assertOptBool,
  assertOptBounded,
  assertOptBoundedInt,
  assertOptEnum,
  assertOptStrArray,
  assertStr,
  failCfg,
  isPlainObject,
  validateBridge,
  validateBudgets,
  validateHttpConfig,
  validateLocalConfig,
  validateSmokeConfig,
  validateWaivers,
} from './config-validate-sections.ts';
import type { RimLocale } from './locale.ts';
import type {
  AuditPreset,
  DeviceMode,
  RimConfig,
  SiteProfile,
} from './types.ts';

const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype']);
const AUDIT_PRESETS = new Set<AuditPreset>(['quick', 'ci', 'full']);
const SITE_PROFILE_SET = new Set<SiteProfile>(['landing', 'app', 'docs-spa']);
const LOAD_RUNNERS = new Set(['builtin', 'auto', 'h2load', 'oha']);

function validateProbeConfigs(
  raw: Record<string, unknown>,
  locale: RimLocale,
): void {
  if (raw.proto !== undefined) {
    const obj = assertObj(raw.proto, 'proto', locale);
    for (const k of ['enabled', 'check304', 'checkPreloads', 'checkH2H3']) {
      assertOptBool(obj[k], `proto.${k}`, locale);
    }
    assertOptBounded(
      obj.h2h3TimeoutMs,
      'proto.h2h3TimeoutMs',
      1000,
      120_000,
      locale,
    );
  }
  if (raw.sec !== undefined) {
    const obj = assertObj(raw.sec, 'sec', locale);
    for (const k of ['enabled', 'checkCsp', 'checkTls', 'runTestssl']) {
      assertOptBool(obj[k], `sec.${k}`, locale);
    }
    assertOptBounded(obj.tlsMinCertDays, 'sec.tlsMinCertDays', 7, 365, locale);
    assertOptStrArray(obj.requireHeaders, 'sec.requireHeaders', locale);
    assertOptStrArray(obj.warnHeaders, 'sec.warnHeaders', locale);
    assertOptStrArray(obj.forbidHeaders, 'sec.forbidHeaders', locale);
  }
  if (raw.perf !== undefined) {
    const obj = assertObj(raw.perf, 'perf', locale);
    assertOptBool(obj.enabled, 'perf.enabled', locale);
    assertOptBoundedInt(obj.noiseRetries, 'perf.noiseRetries', 0, 5, locale);
    for (const dev of ['mobile', 'desktop'] as const) {
      if (obj[dev] !== undefined) {
        const devObj = assertObj(obj[dev], `perf.${dev}`, locale);
        for (const [k, min, max] of THRESHOLD_BOUNDS) {
          assertOptBounded(devObj[k], `perf.${dev}.${k}`, min, max, locale);
        }
      }
    }
  }
  if (raw.quality !== undefined) {
    const obj = assertObj(raw.quality, 'quality', locale);
    for (const k of [
      'enabled',
      'checkLinks',
      'checkExternalLinks',
      'checkAnchors',
      'checkAxe',
      'runAxe',
      'runLychee',
    ]) {
      assertOptBool(obj[k], `quality.${k}`, locale);
    }
    assertOptBounded(obj.maxLinks, 'quality.maxLinks', 1, 200, locale);
    assertOptBounded(
      obj.maxExternalLinks,
      'quality.maxExternalLinks',
      1,
      100,
      locale,
    );
    assertOptStrArray(obj.axeTags, 'quality.axeTags', locale);
    validateSmokeConfig(obj.smoke, locale);
  }
  if (raw.load !== undefined) {
    const obj = assertObj(raw.load, 'load', locale);
    assertOptBool(obj.enabled, 'load.enabled', locale);
    assertOptBounded(obj.concurrency, 'load.concurrency', 1, 20, locale);
    assertOptBounded(obj.durationMs, 'load.durationMs', 200, 15_000, locale);
    assertOptBounded(obj.maxRequests, 'load.maxRequests', 1, 500, locale);
    assertOptEnum(obj.runner, LOAD_RUNNERS, 'load.runner', locale);
  }
}

function assertNoForbiddenKeys(
  value: unknown,
  locale: RimLocale,
  depth = 0,
): void {
  if (depth > 16) {
    failCfg(
      locale,
      '配置文件嵌套深度超过安全上限 (16 层)',
      'Configuration nesting depth exceeds safety limit (16)',
    );
  }
  if (value === null || typeof value !== 'object') return;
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

function validateDevicesArray(
  raw: unknown,
  field: string,
  locale: RimLocale,
): readonly DeviceMode[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw) || raw.length === 0) {
    failCfg(
      locale,
      `配置字段 ${field} 须为非空数组 (元素仅限 mobile / desktop)`,
      `Config field ${field} must be a non-empty array of mobile / desktop`,
    );
  }
  const out: DeviceMode[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (item !== 'mobile' && item !== 'desktop') {
      failCfg(
        locale,
        `非法 ${field} 值: ${String(item)} (仅支持 mobile | desktop)`,
        `Invalid ${field === 'presets' ? 'preset' : field} value: ${String(item)} (expected mobile | desktop)`,
      );
    }
    if (!seen.has(item)) {
      seen.add(item);
      out.push(item);
    }
  }
  return out;
}

/** 校验并归一化原始配置对象 (纯函数) */
export function validateRimConfig(
  raw: unknown,
  locale: RimLocale = 'zh',
): RimConfig {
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
  assertStr(raw.name, 'name', locale, false, true);
  assertStr(raw.baseUrl, 'baseUrl', locale, false, true);
  assertStr(raw.url, 'url', locale, false, true);
  assertStr(raw.path, 'path', locale, false);
  assertOptStrArray(raw.routes, 'routes', locale);
  assertOptEnum(raw.preset, AUDIT_PRESETS, 'preset', locale);
  assertOptEnum(raw.siteProfile, SITE_PROFILE_SET, 'siteProfile', locale);
  for (const k of ['strict', 'coldGpu', 'writeReports']) {
    assertOptBool(raw[k], k, locale);
  }

  const devices = validateDevicesArray(raw.devices, 'devices', locale);
  const presets = validateDevicesArray(raw.presets, 'presets', locale);
  const bridge = validateBridge(raw.bridge, locale);
  validateLocalConfig(raw.local, locale);
  validateBudgets(raw.budgets, locale);
  validateWaivers(raw.waivers, locale);
  validateHttpConfig(raw.http, locale);
  validateSmokeConfig(raw.smoke, locale);
  validateProbeConfigs(raw, locale);

  if (raw.thresholds !== undefined) {
    const th = assertObj(raw.thresholds, 'thresholds', locale);
    for (const [k, min, max] of THRESHOLD_BOUNDS) {
      assertOptBounded(th[k], `thresholds.${k}`, min, max, locale);
    }
  }
  if (raw.cpuSlowdown !== undefined && raw.cpuSlowdown !== null) {
    assertBounded(raw.cpuSlowdown, 'cpuSlowdown', 0.5, 20, locale);
  }
  assertOptBoundedInt(raw.noiseRetries, 'noiseRetries', 0, 5, locale);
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
    ...(raw as RimConfig),
    ...(devices !== undefined ? { devices } : {}),
    ...(presets !== undefined ? { presets } : {}),
    ...(bridge !== undefined ? { bridge } : {}),
  };
}

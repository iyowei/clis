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

const FORBIDDEN_KEYS: ReadonlySet<string> = new Set([
  '__proto__',
  'constructor',
  'prototype',
]);

const SMOKE_ACTIONS: ReadonlySet<string> = new Set([
  'viewport',
  'navigate',
  'waitUntil',
  'click',
  'setValue',
  'assert',
]);

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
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
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          `配置文件包含禁止键名: ${key}`,
          `Configuration contains forbidden key: ${key}`,
        ),
      );
    }
    assertNoForbiddenKeys(
      (value as Record<string, unknown>)[key],
      locale,
      depth + 1,
    );
  }
}

function assertBoundedNumber(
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
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `配置字段 ${field} 须为 [${min}, ${max}] 范围内的有限数值`,
        `Config field ${field} must be a finite number within [${min}, ${max}]`,
      ),
    );
  }
  return value;
}

function validatePresets(
  raw: unknown,
  locale: SiteGateLocale,
): readonly LighthousePreset[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw) || raw.length === 0) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        '配置字段 presets 须为非空数组 (元素仅限 mobile / desktop)',
        'Config field presets must be a non-empty array of mobile / desktop',
      ),
    );
  }
  const out: LighthousePreset[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (item !== 'mobile' && item !== 'desktop') {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          `非法 preset 值: ${String(item)} (仅支持 mobile | desktop)`,
          `Invalid preset value: ${String(item)} (expected mobile | desktop)`,
        ),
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
  if (!isPlainObject(raw)) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        '配置字段 bridge 须为对象',
        'Config field bridge must be an object',
      ),
    );
  }
  const type = raw.type;
  if (
    type !== 'auto' &&
    type !== 'static' &&
    type !== 'module' &&
    type !== 'command'
  ) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `非法 bridge.type: ${String(type)} (仅支持 auto | static | module | command)`,
        `Invalid bridge.type: ${String(type)} (expected auto | static | module | command)`,
      ),
    );
  }
  if (
    raw.exportKind !== undefined &&
    raw.exportKind !== 'auto' &&
    raw.exportKind !== 'fetch' &&
    raw.exportKind !== 'factory' &&
    raw.exportKind !== 'server'
  ) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `非法 bridge.exportKind: ${String(raw.exportKind)}`,
        `Invalid bridge.exportKind: ${String(raw.exportKind)}`,
      ),
    );
  }
  if (raw.readyTimeoutMs !== undefined) {
    assertBoundedNumber(
      raw.readyTimeoutMs,
      'bridge.readyTimeoutMs',
      500,
      300_000,
      locale,
    );
  }
  return raw as unknown as BridgeConfig;
}

function validateHttpAndSmoke(
  raw: Record<string, unknown>,
  locale: SiteGateLocale,
): void {
  if (raw.http !== undefined) {
    if (!isPlainObject(raw.http)) {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          '配置字段 http 须为对象',
          'Config field http must be an object',
        ),
      );
    }
    if (raw.http.maxTtfbMs !== undefined) {
      assertBoundedNumber(
        raw.http.maxTtfbMs,
        'http.maxTtfbMs',
        1,
        120_000,
        locale,
      );
    }
  }
  if (raw.smoke !== undefined) {
    if (!isPlainObject(raw.smoke)) {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          '配置字段 smoke 须为对象',
          'Config field smoke must be an object',
        ),
      );
    }
    if (raw.smoke.viewport !== undefined) {
      if (!isPlainObject(raw.smoke.viewport)) {
        throw new SiteGateError(
          'CONFIG_INVALID',
          sgT(
            locale,
            '配置字段 smoke.viewport 须为对象',
            'Config field smoke.viewport must be an object',
          ),
        );
      }
      assertBoundedNumber(
        raw.smoke.viewport.width,
        'smoke.viewport.width',
        100,
        7680,
        locale,
      );
      assertBoundedNumber(
        raw.smoke.viewport.height,
        'smoke.viewport.height',
        100,
        4320,
        locale,
      );
    }
    if (raw.smoke.steps !== undefined) {
      if (!Array.isArray(raw.smoke.steps)) {
        throw new SiteGateError(
          'CONFIG_INVALID',
          sgT(
            locale,
            '配置字段 smoke.steps 须为数组',
            'Config field smoke.steps must be an array',
          ),
        );
      }
      for (const step of raw.smoke.steps) {
        if (
          !isPlainObject(step) ||
          typeof step.action !== 'string' ||
          !SMOKE_ACTIONS.has(step.action)
        ) {
          throw new SiteGateError(
            'CONFIG_INVALID',
            sgT(
              locale,
              '配置字段 smoke.steps 包含非法 action',
              'Config field smoke.steps contains an invalid action',
            ),
          );
        }
      }
    }
  }
}

/** 校验并归一化原始配置对象 (纯函数) */
export function validateSiteGateConfig(
  raw: unknown,
  locale: SiteGateLocale = 'zh',
): SiteGateConfig {
  if (!isPlainObject(raw)) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        '配置根必须是 JSON 对象',
        'Configuration root must be a JSON object',
      ),
    );
  }
  assertNoForbiddenKeys(raw, locale);

  if (raw.schemaVersion !== undefined && raw.schemaVersion !== 1) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `不受支持的 schemaVersion: ${String(raw.schemaVersion)} (期望 1)`,
        `Unsupported schemaVersion: ${String(raw.schemaVersion)} (expected 1)`,
      ),
    );
  }

  const presets = validatePresets(raw.presets, locale);
  const bridge = validateBridge(raw.bridge, locale);
  validateHttpAndSmoke(raw, locale);

  if (raw.thresholds !== undefined) {
    if (!isPlainObject(raw.thresholds)) {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          '配置字段 thresholds 须为对象',
          'Config field thresholds must be an object',
        ),
      );
    }
    const th = raw.thresholds;
    if (th.performance !== undefined) {
      assertBoundedNumber(
        th.performance,
        'thresholds.performance',
        0,
        100,
        locale,
      );
    }
    if (th.accessibility !== undefined) {
      assertBoundedNumber(
        th.accessibility,
        'thresholds.accessibility',
        0,
        100,
        locale,
      );
    }
    if (th.bestPractices !== undefined) {
      assertBoundedNumber(
        th.bestPractices,
        'thresholds.bestPractices',
        0,
        100,
        locale,
      );
    }
    if (th.seo !== undefined) {
      assertBoundedNumber(th.seo, 'thresholds.seo', 0, 100, locale);
    }
    if (th.maxLongTasks !== undefined) {
      assertBoundedNumber(
        th.maxLongTasks,
        'thresholds.maxLongTasks',
        0,
        1000,
        locale,
      );
    }
    if (th.maxTbtMs !== undefined) {
      assertBoundedNumber(
        th.maxTbtMs,
        'thresholds.maxTbtMs',
        0,
        60_000,
        locale,
      );
    }
    if (th.maxCls !== undefined) {
      assertBoundedNumber(th.maxCls, 'thresholds.maxCls', 0, 10, locale);
    }
  }

  if (raw.cpuSlowdown !== undefined && raw.cpuSlowdown !== null) {
    assertBoundedNumber(raw.cpuSlowdown, 'cpuSlowdown', 0.5, 20, locale);
  }
  if (raw.timeoutMs !== undefined) {
    assertBoundedNumber(raw.timeoutMs, 'timeoutMs', 1000, 600_000, locale);
  }
  if (raw.outDir !== undefined) {
    if (
      typeof raw.outDir !== 'string' ||
      raw.outDir.trim() === '' ||
      /[\0\r\n]/.test(raw.outDir)
    ) {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(locale, '配置字段 outDir 无效', 'Config field outDir is invalid'),
      );
    }
  }
  if (raw.strictAllowSkip !== undefined) {
    if (
      !Array.isArray(raw.strictAllowSkip) ||
      raw.strictAllowSkip.some(
        (item) => typeof item !== 'string' || item.trim() === '',
      )
    ) {
      throw new SiteGateError(
        'CONFIG_INVALID',
        sgT(
          locale,
          '配置字段 strictAllowSkip 须为非空字符串数组',
          'Config field strictAllowSkip must be an array of non-empty strings',
        ),
      );
    }
  }

  return {
    ...(raw as SiteGateConfig),
    ...(presets !== undefined ? { presets } : {}),
    ...(bridge !== undefined ? { bridge } : {}),
  };
}

/**
 * `.rig.json` 与 `package.json#rig` 配置加载、校验与合并。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { RigError } from './errors.ts';
import { ALL_PROBE_IDS } from './rules.ts';
import type {
  RigConfig,
  RigLocale,
  RigPreset,
  RigProbeId,
  RigStackId,
  WaiverRule,
} from './types.ts';

const VALID_PROBES = new Set<string>(ALL_PROBE_IDS);
const VALID_PRESETS = new Set<string>(['quick', 'ci', 'full']);
const VALID_STACKS = new Set<string>([
  'bun-ts',
  'node-ts',
  'go',
  'rust',
  'python',
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function validateStringList<T extends string>(
  raw: unknown,
  validSet: ReadonlySet<string>,
  fieldName: string,
  locale: RigLocale,
): T[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw)) {
    throw new RigError(
      'INVALID_CONFIG',
      locale === 'en'
        ? `Config "${fieldName}" must be an array of strings`
        : `配置项 "${fieldName}" 必须是字符串数组`,
    );
  }
  const out: T[] = [];
  for (const item of raw) {
    if (typeof item !== 'string' || !validSet.has(item)) {
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? `Invalid value "${String(item)}" in "${fieldName}"`
          : `配置项 "${fieldName}" 包含非法值 "${String(item)}"`,
      );
    }
    out.push(item as T);
  }
  return out;
}

function validateWaivers(
  raw: unknown,
  locale: RigLocale,
): WaiverRule[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw)) {
    throw new RigError(
      'INVALID_CONFIG',
      locale === 'en'
        ? 'Config "waivers" must be an array'
        : '配置项 "waivers" 必须是数组',
    );
  }
  const out: WaiverRule[] = [];
  for (const item of raw) {
    if (!isRecord(item)) {
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? 'Each waiver entry must be an object with ruleId and reason'
          : '每条 waiver 必须是包含 ruleId 与 reason 的对象',
      );
    }
    const ruleId = typeof item.ruleId === 'string' ? item.ruleId.trim() : '';
    const reason = typeof item.reason === 'string' ? item.reason.trim() : '';
    if (!ruleId || !reason) {
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? 'Waiver entry requires non-empty string ruleId and reason'
          : 'waiver 条目必须提供非空字符串 ruleId 与 reason',
      );
    }
    let probe: RigProbeId | undefined;
    if (item.probe !== undefined) {
      if (typeof item.probe !== 'string' || !VALID_PROBES.has(item.probe)) {
        throw new RigError(
          'INVALID_CONFIG',
          locale === 'en'
            ? `Invalid waiver probe "${String(item.probe)}"`
            : `waiver 中包含非法 probe "${String(item.probe)}"`,
        );
      }
      probe = item.probe as RigProbeId;
    }
    out.push({ ruleId, reason, ...(probe !== undefined ? { probe } : {}) });
  }
  return out;
}

export function validateRigConfig(
  raw: unknown,
  locale: RigLocale = 'zh',
): RigConfig {
  if (!isRecord(raw)) {
    throw new RigError(
      'INVALID_CONFIG',
      locale === 'en'
        ? 'rig configuration must be a JSON object'
        : 'rig 配置必须是 JSON 对象',
    );
  }
  if (
    raw.preset !== undefined &&
    (typeof raw.preset !== 'string' || !VALID_PRESETS.has(raw.preset))
  ) {
    throw new RigError(
      'INVALID_CONFIG',
      locale === 'en'
        ? `Invalid preset "${String(raw.preset)}" (expected quick | ci | full)`
        : `非法 preset "${String(raw.preset)}"（可选 quick | ci | full）`,
    );
  }
  if (raw.strict !== undefined && typeof raw.strict !== 'boolean') {
    throw new RigError(
      'INVALID_CONFIG',
      locale === 'en'
        ? 'Config "strict" must be boolean'
        : '配置项 "strict" 必须是布尔值',
    );
  }
  let compose: string | readonly string[] | undefined;
  if (raw.compose !== undefined) {
    if (typeof raw.compose === 'string') {
      compose = raw.compose;
    } else if (
      Array.isArray(raw.compose) &&
      raw.compose.every((v) => typeof v === 'string')
    ) {
      compose = raw.compose as string[];
    } else {
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? 'Config "compose" must be a path string or string array'
          : '配置项 "compose" 必须是路径字符串或字符串数组',
      );
    }
  }
  return {
    ...(raw.preset !== undefined ? { preset: raw.preset as RigPreset } : {}),
    ...(raw.strict !== undefined ? { strict: raw.strict as boolean } : {}),
    ...(typeof raw.containerfile === 'string'
      ? { containerfile: raw.containerfile }
      : {}),
    ...(compose !== undefined ? { compose } : {}),
    ...(typeof raw.service === 'string' ? { service: raw.service } : {}),
    ...(validateStringList<RigProbeId>(
      raw.only,
      VALID_PROBES,
      'only',
      locale,
    ) !== undefined
      ? {
          only: validateStringList<RigProbeId>(
            raw.only,
            VALID_PROBES,
            'only',
            locale,
          ),
        }
      : {}),
    ...(validateStringList<RigProbeId>(
      raw.skip,
      VALID_PROBES,
      'skip',
      locale,
    ) !== undefined
      ? {
          skip: validateStringList<RigProbeId>(
            raw.skip,
            VALID_PROBES,
            'skip',
            locale,
          ),
        }
      : {}),
    ...(validateStringList<RigStackId>(
      raw.stacks,
      VALID_STACKS,
      'stacks',
      locale,
    ) !== undefined
      ? {
          stacks: validateStringList<RigStackId>(
            raw.stacks,
            VALID_STACKS,
            'stacks',
            locale,
          ),
        }
      : {}),
    ...(validateWaivers(raw.waivers, locale) !== undefined
      ? { waivers: validateWaivers(raw.waivers, locale) }
      : {}),
    ...(isRecord(raw.runtime) ? { runtime: raw.runtime } : {}),
  };
}

export function loadRigConfig(
  targetDir: string,
  explicitPath?: string,
  locale: RigLocale = 'zh',
): { readonly config: RigConfig; readonly configPath: string | null } {
  if (explicitPath !== undefined) {
    const abs = resolve(targetDir, explicitPath);
    if (!existsSync(abs)) {
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? `Config file not found: ${abs}`
          : `未找到配置文件: ${abs}`,
      );
    }
    try {
      const parsed = JSON.parse(readFileSync(abs, 'utf8')) as unknown;
      return { config: validateRigConfig(parsed, locale), configPath: abs };
    } catch (err) {
      if (err instanceof RigError) throw err;
      throw new RigError(
        'INVALID_CONFIG',
        locale === 'en'
          ? `Failed to parse JSON config ${abs}: ${err instanceof Error ? err.message : String(err)}`
          : `解析配置文件失败 ${abs}: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }

  const rigJson = join(targetDir, '.rig.json');
  if (existsSync(rigJson)) {
    return loadRigConfig(targetDir, rigJson, locale);
  }

  const pkgJson = join(targetDir, 'package.json');
  if (existsSync(pkgJson)) {
    try {
      const parsed = JSON.parse(readFileSync(pkgJson, 'utf8')) as {
        rig?: unknown;
      };
      if (parsed.rig !== undefined) {
        return {
          config: validateRigConfig(parsed.rig, locale),
          configPath: `${pkgJson}#rig`,
        };
      }
    } catch (err) {
      if (err instanceof RigError) throw err;
      // 非法 package.json 不阻塞基础审计，交由上层检查暴露
    }
  }

  return { config: {}, configPath: null };
}

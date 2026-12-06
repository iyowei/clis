/**
 * `site-gate` 配置发现、安全读取与默认值常量 (`config.ts`)。
 * 优先级: 显式 --config > SITE_GATE_CONFIG > cwd (.site-gate.json / site-gate.config.json / .site-gaterc.json / package.json#siteGate)。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { validateSiteGateConfig } from './config-validate.ts';
import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import type { LighthouseThresholds, SiteGateConfig } from './types.ts';

export { validateSiteGateConfig };

export const DEFAULT_CONFIG_FILENAMES = [
  '.site-gate.json',
  'site-gate.config.json',
  '.site-gaterc.json',
] as const;

export const DEFAULT_THRESHOLDS: LighthouseThresholds = Object.freeze({
  performance: 90,
  accessibility: 90,
  bestPractices: 90,
  seo: 90,
  maxLongTasks: 0,
});

export interface DiscoveredConfigPath {
  readonly path: string;
  readonly source: 'explicit' | 'env' | 'file' | 'package-json';
}

/** 按优先级定位配置文件 (不读入文件内容, package.json 仅探测是否存在 siteGate 字段) */
export function resolveSiteGateConfigPath(
  options: {
    readonly cwd?: string;
    readonly configPath?: string;
    readonly env?: NodeJS.ProcessEnv;
  } = {},
): DiscoveredConfigPath | null {
  const cwd = resolve(options.cwd ?? process.cwd());
  const env = options.env ?? process.env;

  const explicit = options.configPath?.trim();
  if (explicit !== undefined && explicit !== '') {
    return { path: resolve(cwd, explicit), source: 'explicit' };
  }

  const fromEnv = env.SITE_GATE_CONFIG?.trim();
  if (fromEnv !== undefined && fromEnv !== '') {
    return { path: resolve(cwd, fromEnv), source: 'env' };
  }

  for (const name of DEFAULT_CONFIG_FILENAMES) {
    const candidate = join(cwd, name);
    if (existsSync(candidate)) {
      return { path: candidate, source: 'file' };
    }
  }

  const pkgPath = join(cwd, 'package.json');
  if (existsSync(pkgPath)) {
    try {
      const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
        siteGate?: unknown;
      };
      if (parsed.siteGate !== undefined) {
        return { path: pkgPath, source: 'package-json' };
      }
    } catch {
      // package.json 损坏时跳过自动发现
    }
  }

  return null;
}

export interface LoadedSiteGateConfig {
  readonly path: string | null;
  readonly config: SiteGateConfig;
}

/** 加载并校验项目配置文件 (未显式指定且磁盘不存在时返回空配置) */
export function loadSiteGateConfig(
  options: {
    readonly cwd?: string;
    readonly configPath?: string;
    readonly env?: NodeJS.ProcessEnv;
    readonly locale?: SiteGateLocale;
  } = {},
): LoadedSiteGateConfig {
  const locale = options.locale ?? 'zh';
  const discovered = resolveSiteGateConfigPath(options);
  if (discovered === null) {
    return { path: null, config: {} };
  }
  if (!existsSync(discovered.path)) {
    throw new SiteGateError(
      'CONFIG_NOT_FOUND',
      sgT(
        locale,
        `找不到配置文件: ${discovered.path}`,
        `Configuration file not found: ${discovered.path}`,
      ),
    );
  }
  let rawText: string;
  try {
    rawText = readFileSync(discovered.path, 'utf8');
  } catch (error) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `读取配置文件失败 (${discovered.path}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
        `Failed to read configuration file (${discovered.path}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
      ),
      undefined,
      error,
    );
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (error) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        `配置文件不是合法 JSON (${discovered.path}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
        `Configuration file is not valid JSON (${discovered.path}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
      ),
      undefined,
      error,
    );
  }

  const targetObj =
    discovered.source === 'package-json'
      ? (parsed as { siteGate?: unknown }).siteGate
      : parsed;

  return {
    path: discovered.path,
    config: validateSiteGateConfig(targetObj, locale),
  };
}

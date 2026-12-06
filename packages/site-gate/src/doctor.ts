/**
 * `@iyowei/site-gate` 只读环境体检 (`diagnoseSiteGate` / `site-gate doctor`)。
 * 严格零副作用: 不启动浏览器、不启动本地服务、不发外网请求。
 */
import { existsSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

import { detectDefaultStaticDir, splitSafeCommand } from './bridge.ts';
import { resolveChromePath } from './chrome.ts';
import { loadSiteGateConfig, resolveSiteGateConfigPath } from './config.ts';
import { probeLighthousePackage } from './lighthouse-gate.ts';
import { type SiteGateLocale, pickLocale, sgT } from './locale.ts';
import {
  getRuntimeInfo,
  isExistingFile,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
} from './runtime.ts';
import type {
  SiteGateConfig,
  SiteGateDeps,
  SiteGateDoctorReport,
} from './types.ts';

/** 严格只读环境、依赖、浏览器与默认桥接体检 (`site-gate doctor`) */
export function diagnoseSiteGate(
  options: {
    readonly cwd?: string;
    readonly configPath?: string;
    readonly chromePath?: string;
    readonly locale?: SiteGateLocale;
  } = {},
  deps: Pick<SiteGateDeps, 'resolveChrome'> = {},
): SiteGateDoctorReport {
  const locale = pickLocale(options.locale);
  const cwd = resolve(options.cwd ?? process.cwd());
  const runtime = getRuntimeInfo();
  const lhProbe = probeLighthousePackage(cwd);
  const chrome =
    deps.resolveChrome !== undefined
      ? deps.resolveChrome(options.chromePath)
      : resolveChromePath({ explicitPath: options.chromePath });

  const discovered = resolveSiteGateConfigPath({
    cwd,
    configPath: options.configPath,
  });
  let configValid = true;
  let configError: string | undefined;
  let loadedConfig: SiteGateConfig = {};
  if (discovered !== null) {
    try {
      loadedConfig = loadSiteGateConfig({
        cwd,
        configPath: options.configPath,
        locale,
      }).config;
    } catch (error) {
      configValid = false;
      configError = error instanceof Error ? error.message : String(error);
    }
  }

  const projectRoot = discovered !== null ? dirname(discovered.path) : cwd;
  let defaultBridge: SiteGateDoctorReport['defaultBridge'];
  if (loadedConfig.url !== undefined && loadedConfig.url.trim() !== '') {
    defaultBridge = {
      detected: true,
      mode: 'url',
      detail: loadedConfig.url,
    };
  } else if (loadedConfig.bridge?.type === 'module') {
    const entry = loadedConfig.bridge.entry?.trim() ?? '';
    const entryAbs = entry !== '' ? resolve(projectRoot, entry) : '';
    const entryFound = entryAbs !== '' && isExistingFile(entryAbs);
    defaultBridge = {
      detected: entryFound,
      mode: 'module',
      detail: entryFound
        ? entry
        : sgT(
            locale,
            `模块桥接入口不存在: ${entry || '(空)'}`,
            `Module bridge entry not found: ${entry || '(empty)'}`,
          ),
    };
  } else if (loadedConfig.bridge?.type === 'command') {
    let rawBin = '';
    if (
      loadedConfig.bridge.argv !== undefined &&
      loadedConfig.bridge.argv.length > 0
    ) {
      rawBin = loadedConfig.bridge.argv[0] ?? '';
    } else if (loadedConfig.bridge.command !== undefined) {
      try {
        rawBin = splitSafeCommand(loadedConfig.bridge.command, locale)[0] ?? '';
      } catch {
        rawBin = '';
      }
    }
    const binOk =
      rawBin !== '' &&
      (isPlatformAbsolutePath(rawBin)
        ? isExistingFile(rawBin)
        : resolveAbsoluteFromPath([rawBin]) !== null);
    defaultBridge = {
      detected: binOk,
      mode: 'command',
      detail:
        loadedConfig.bridge.argv?.join(' ') ??
        loadedConfig.bridge.command ??
        'command',
    };
  } else {
    const configuredDir = loadedConfig.bridge?.dir?.trim();
    const staticDir =
      configuredDir !== undefined && configuredDir !== ''
        ? resolve(projectRoot, configuredDir)
        : detectDefaultStaticDir(projectRoot);
    let dirExists = false;
    if (staticDir !== null && existsSync(staticDir)) {
      try {
        dirExists = statSync(staticDir).isDirectory();
      } catch {
        dirExists = false;
      }
    }
    if (staticDir !== null && dirExists) {
      defaultBridge = {
        detected: true,
        mode: 'static',
        detail: staticDir,
      };
    } else if (staticDir !== null) {
      defaultBridge = {
        detected: false,
        mode: 'static',
        detail: sgT(
          locale,
          `静态目录不存在: ${staticDir}`,
          `Static directory does not exist: ${staticDir}`,
        ),
      };
    } else {
      defaultBridge = {
        detected: false,
        mode: 'none',
        detail: sgT(
          locale,
          '未检测到配置或静态站点构建目录',
          'No config or static build directory detected',
        ),
      };
    }
  }

  return {
    runtime,
    lighthouse: lhProbe,
    chrome: {
      available: chrome.path !== null,
      path: chrome.path,
      source: chrome.source,
    },
    config: {
      path: discovered?.path ?? null,
      valid: configValid,
      ...(configError !== undefined ? { error: configError } : {}),
    },
    defaultBridge,
  };
}

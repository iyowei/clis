/**
 * `@iyowei/site-gate` 只读环境体检 (`diagnoseSiteGate` / `site-gate doctor`)。
 * 探测全部 7 类核心与可选外部适配器 (运行时、内置 lighthouse、Chrome/Chromium、
 * `testssl.sh`、`h2load`、`oha`、`lychee`、`axe`) 的绝对路径、版本、就绪状态与精确安装命令。
 * 严格零副作用: 不启动本地服务、不发外网请求。
 */
import { execFileSync } from 'node:child_process';
import { existsSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { detectDefaultStaticDir, splitSafeCommand } from './bridge.ts';
import { resolveChromePath } from './chrome.ts';
import { loadSiteGateConfig, resolveSiteGateConfigPath } from './config.ts';
import { probeLighthousePackage } from './lighthouse-gate.ts';
import {
  type SiteGateLocale,
  pickLocale,
  sanitizeLine,
  sgT,
} from './locale.ts';
import {
  getRuntimeInfo,
  isExistingFile,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
} from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type {
  DoctorAdapterStatus,
  SiteGateConfig,
  SiteGateDeps,
  SiteGateDoctorReport,
} from './types.ts';

function defaultProbeBinVersion(
  binPath: string,
  args: readonly string[],
): string | null {
  try {
    const inv = buildSafeSpawnInvocation(binPath, args);
    const out = execFileSync(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 3000,
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    const firstLine = out
      .split(/\r?\n/)
      .map((l) => sanitizeLine(l))
      .find((l) => l !== '');
    return firstLine ? firstLine.slice(0, 80) : null;
  } catch {
    return null;
  }
}

function installHintFor(
  tool: 'chrome' | 'testssl' | 'h2load' | 'oha' | 'lychee' | 'axe',
  platform: NodeJS.Platform,
): string {
  if (tool === 'chrome') {
    if (platform === 'darwin') return 'brew install --cask google-chrome';
    if (platform === 'win32') return 'winget install Google.Chrome';
    return 'sudo apt install -y chromium || sudo apt install -y google-chrome-stable';
  }
  if (tool === 'testssl') {
    if (platform === 'darwin') return 'brew install testssl';
    if (platform === 'win32')
      return 'scoop install testssl (or WSL: apt install testssl.sh)';
    return 'sudo apt install -y testssl.sh';
  }
  if (tool === 'h2load') {
    if (platform === 'darwin') return 'brew install nghttp2';
    if (platform === 'win32') return 'scoop install nghttp2';
    return 'sudo apt install -y nghttp2-client';
  }
  if (tool === 'oha') {
    if (platform === 'darwin') return 'brew install oha';
    if (platform === 'win32') return 'winget install hatoo.oha';
    return 'cargo install oha';
  }
  if (tool === 'lychee') {
    if (platform === 'darwin') return 'brew install lychee';
    if (platform === 'win32') return 'winget install lycheeverse.lychee';
    return 'cargo install lychee';
  }
  return 'bun add -g @axe-core/cli  # or: npm i -g @axe-core/cli';
}

function probeOptionalAdapter(options: {
  readonly name: 'testssl' | 'h2load' | 'oha' | 'lychee' | 'axe';
  readonly binNames: readonly string[];
  readonly versionArgs: readonly string[];
  readonly platform: NodeJS.Platform;
  readonly resolveBin: (names: readonly string[]) => string | null;
  readonly probeVersion: (
    binPath: string,
    args: readonly string[],
  ) => string | null;
}): DoctorAdapterStatus {
  const path = options.resolveBin(options.binNames);
  const installHint = installHintFor(options.name, options.platform);
  if (path === null) {
    return {
      name: options.name,
      available: false,
      path: null,
      version: null,
      status: 'missing',
      installHint,
    };
  }
  return {
    name: options.name,
    available: true,
    path,
    version: options.probeVersion(path, options.versionArgs),
    status: 'ready',
    installHint,
  };
}

function detectDefaultBridgeInfo(input: {
  readonly loadedConfig: SiteGateConfig;
  readonly projectRoot: string;
  readonly locale: SiteGateLocale;
  readonly resolveBin: (names: readonly string[]) => string | null;
}): SiteGateDoctorReport['defaultBridge'] {
  const { loadedConfig, projectRoot, locale, resolveBin } = input;
  const effectiveBridge = loadedConfig.bridge ?? loadedConfig.local?.bridge;
  const targetUrlCfg = loadedConfig.url ?? loadedConfig.baseUrl;

  if (effectiveBridge?.type === 'module') {
    const entry = effectiveBridge.entry?.trim() ?? '';
    const entryAbs = entry !== '' ? resolve(projectRoot, entry) : '';
    const entryFound = entryAbs !== '' && isExistingFile(entryAbs);
    return {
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
  }
  if (
    effectiveBridge?.type === 'command' ||
    (loadedConfig.local?.startCommand?.length ?? 0) > 0
  ) {
    let rawBin = '';
    if (
      effectiveBridge?.argv !== undefined &&
      effectiveBridge.argv.length > 0
    ) {
      rawBin = effectiveBridge.argv[0] ?? '';
    } else if (
      loadedConfig.local?.startCommand !== undefined &&
      loadedConfig.local.startCommand.length > 0
    ) {
      rawBin = loadedConfig.local.startCommand[0] ?? '';
    } else if (effectiveBridge?.command !== undefined) {
      try {
        rawBin = splitSafeCommand(effectiveBridge.command, locale)[0] ?? '';
      } catch {
        rawBin = '';
      }
    }
    const binOk =
      rawBin !== '' &&
      (isPlatformAbsolutePath(rawBin)
        ? isExistingFile(rawBin)
        : resolveBin([rawBin]) !== null);
    return {
      detected: binOk,
      mode: 'command',
      detail:
        effectiveBridge?.argv?.join(' ') ??
        loadedConfig.local?.startCommand?.join(' ') ??
        effectiveBridge?.command ??
        'command',
    };
  }
  if (targetUrlCfg !== undefined && targetUrlCfg.trim() !== '') {
    return {
      detected: true,
      mode: 'url',
      detail: targetUrlCfg,
    };
  }
  const configuredDir = effectiveBridge?.dir?.trim();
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
    return {
      detected: true,
      mode: 'static',
      detail: staticDir,
    };
  }
  if (staticDir !== null) {
    return {
      detected: false,
      mode: 'static',
      detail: sgT(
        locale,
        `静态目录不存在: ${staticDir}`,
        `Static directory does not exist: ${staticDir}`,
      ),
    };
  }
  return {
    detected: false,
    mode: 'none',
    detail: sgT(
      locale,
      '未检测到配置或静态站点构建目录',
      'No config or static build directory detected',
    ),
  };
}

/** 严格只读环境、依赖、浏览器、可选外部适配器与默认桥接体检 (`site-gate doctor`) */
export function diagnoseSiteGate(
  options: {
    readonly cwd?: string;
    readonly configPath?: string;
    readonly chromePath?: string;
    readonly locale?: SiteGateLocale;
  } = {},
  deps: Pick<
    SiteGateDeps,
    'resolveChrome' | 'resolveAdapterBin' | 'probeBinVersion'
  > = {},
): SiteGateDoctorReport {
  const locale = pickLocale(options.locale);
  const cwd = resolve(options.cwd ?? process.cwd());
  const runtime = getRuntimeInfo();
  const lhProbe = probeLighthousePackage(cwd);
  const chrome =
    deps.resolveChrome !== undefined
      ? deps.resolveChrome(options.chromePath)
      : resolveChromePath({ explicitPath: options.chromePath });
  const resolveBin =
    deps.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));
  const probeVersion = deps.probeBinVersion ?? defaultProbeBinVersion;

  let chromeVersion: string | null = null;
  if (
    chrome.path !== null &&
    (deps.resolveChrome === undefined || deps.probeBinVersion !== undefined)
  ) {
    chromeVersion = probeVersion(chrome.path, ['--version']);
  }

  const adapters = {
    testssl: probeOptionalAdapter({
      name: 'testssl',
      binNames: ['testssl.sh', 'testssl'],
      versionArgs: ['--version'],
      platform: runtime.platform,
      resolveBin,
      probeVersion,
    }),
    h2load: probeOptionalAdapter({
      name: 'h2load',
      binNames: ['h2load'],
      versionArgs: ['--version'],
      platform: runtime.platform,
      resolveBin,
      probeVersion,
    }),
    oha: probeOptionalAdapter({
      name: 'oha',
      binNames: ['oha'],
      versionArgs: ['--version'],
      platform: runtime.platform,
      resolveBin,
      probeVersion,
    }),
    lychee: probeOptionalAdapter({
      name: 'lychee',
      binNames: ['lychee'],
      versionArgs: ['--version'],
      platform: runtime.platform,
      resolveBin,
      probeVersion,
    }),
    axe: probeOptionalAdapter({
      name: 'axe',
      binNames: ['axe'],
      versionArgs: ['--version'],
      platform: runtime.platform,
      resolveBin,
      probeVersion,
    }),
  };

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
  const defaultBridge = detectDefaultBridgeInfo({
    loadedConfig,
    projectRoot,
    locale,
    resolveBin,
  });

  return {
    runtime,
    lighthouse: lhProbe,
    chrome: {
      available: chrome.path !== null,
      path: chrome.path,
      version: chromeVersion,
      source: chrome.source,
      ...(chrome.path === null
        ? { installHint: installHintFor('chrome', runtime.platform) }
        : {}),
    },
    adapters,
    config: {
      path: discovered?.path ?? null,
      valid: configValid,
      ...(configError !== undefined ? { error: configError } : {}),
    },
    defaultBridge,
  };
}

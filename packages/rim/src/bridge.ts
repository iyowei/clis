/**
 * 统一目标桥接编排器:
 * 1) 远端 / 直连 URL (`url`)
 * 2) 进程内模块桥接 (`module`: 直接挂载 `fetch` / 工厂函数 / `start()` 到 127.0.0.1:0, 0 额外子进程)
 * 3) 外部命令桥接 (`command`: 委托 `bridge-command.ts`)
 * 4) 默认静态服务桥接 (`static` 或 `auto` 自动发现 `dist/web` / `dist` / `build` / `out` / `public` / `.`)
 */
import { existsSync, realpathSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { splitSafeCommand, startCommandBridge } from './bridge-command.ts';
import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import {
  assertSafeHttpUrl,
  isPathWithinRoot,
  resolveSameOriginUrl,
  startFetchServer,
} from './runtime.ts';
import { createStaticSiteServer } from './static-server.ts';
import type {
  BridgeConfig,
  LocalServerConfig,
  ModuleExportKind,
  RunningTarget,
} from './types.ts';

export { splitSafeCommand };

export const AUTO_STATIC_CANDIDATES = [
  'dist/web',
  'dist',
  'storybook-static',
  '.vitepress/dist',
  'docs/.vitepress/dist',
  'build',
  'out',
  '_site',
  'site',
  'public',
  '.',
] as const;

/** 在目录中探测首个包含 `index.html` 的默认静态输出目录 */
export function detectDefaultStaticDir(projectRoot: string): string | null {
  for (const rel of AUTO_STATIC_CANDIDATES) {
    const dirAbs = resolve(projectRoot, rel);
    if (existsSync(join(dirAbs, 'index.html'))) {
      return dirAbs;
    }
  }
  return null;
}

function normalizeEntryPath(rawPath?: string): string {
  const trimmed = rawPath?.trim() ?? '';
  if (trimmed === '' || trimmed === '/') return '/';
  return trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
}

function assertPathWithinProject(
  projectRoot: string,
  targetPath: string,
  locale: RimLocale,
): string {
  const realRoot = (realpathSync.native ?? realpathSync)(resolve(projectRoot));
  const absTarget = resolve(projectRoot, targetPath);
  if (!existsSync(absTarget)) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `模块桥接入口不存在: ${targetPath}`,
        `Module bridge entry does not exist: ${targetPath}`,
      ),
    );
  }
  const realTarget = (realpathSync.native ?? realpathSync)(absTarget);
  if (!isPathWithinRoot(realRoot, realTarget)) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `安全拦截: 模块桥接路径不可逃出项目根目录 (${targetPath})`,
        `Security error: module bridge path must stay within project root (${targetPath})`,
      ),
    );
  }
  return realTarget;
}

type FetchFn = (req: Request) => Response | Promise<Response>;

async function resolveModuleServer(
  mod: Record<string, unknown>,
  bridge: BridgeConfig,
  locale: RimLocale,
): Promise<{
  fetch?: FetchFn;
  customServer?: { url: string; stop: () => Promise<void> };
}> {
  if (bridge.beforeStart !== undefined && bridge.beforeStart !== '') {
    const hook = mod[bridge.beforeStart];
    if (typeof hook !== 'function') {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          `模块桥接缺少 beforeStart 导出函数: ${bridge.beforeStart}`,
          `Module bridge missing beforeStart export function: ${bridge.beforeStart}`,
        ),
      );
    }
    await (hook as () => unknown | Promise<unknown>)();
  }

  const kind: ModuleExportKind = bridge.exportKind ?? 'auto';
  const rawExport =
    bridge.export !== undefined && bridge.export !== ''
      ? mod[bridge.export]
      : (mod.startRimServer ?? mod.fetch ?? mod.handleRequest ?? mod.default);

  if (rawExport === undefined) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `模块桥接未找到可用导出 (${bridge.export ?? 'startRimServer | fetch | handleRequest | default'})`,
        `Module bridge did not expose a usable export (${bridge.export ?? 'startRimServer | fetch | handleRequest | default'})`,
      ),
    );
  }

  if (
    kind === 'server' ||
    (kind === 'auto' &&
      bridge.export === undefined &&
      typeof mod.startRimServer === 'function')
  ) {
    const started = await (
      rawExport as () => Promise<{
        url: string;
        stop?: () => Promise<void> | void;
      }>
    )();
    if (typeof started?.url !== 'string') {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          'server 桥接未返回有效的 { url } 对象',
          'Server bridge did not return a valid { url } object',
        ),
      );
    }
    return {
      customServer: {
        url: started.url,
        stop: async () => {
          await started.stop?.();
        },
      },
    };
  }

  if (kind === 'factory') {
    if (typeof rawExport !== 'function') {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          'factory 桥接导出必须为函数',
          'Factory bridge export must be a function',
        ),
      );
    }
    const created = (await (
      rawExport as () => unknown | Promise<unknown>
    )()) as {
      fetch?: unknown;
    } | null;
    if (typeof created?.fetch !== 'function') {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          'factory 桥接返回值缺少 fetch 函数',
          'Factory bridge return value is missing a fetch function',
        ),
      );
    }
    return { fetch: created.fetch as FetchFn };
  }

  if (
    typeof rawExport === 'object' &&
    rawExport !== null &&
    typeof (rawExport as { fetch?: unknown }).fetch === 'function'
  ) {
    return { fetch: (rawExport as { fetch: FetchFn }).fetch };
  }
  if (typeof rawExport === 'function') {
    return { fetch: rawExport as FetchFn };
  }

  throw new RimError(
    'BRIDGE_FAILED',
    rimT(
      locale,
      '模块桥接导出形态不受支持',
      'Unsupported module bridge export shape',
    ),
  );
}

function assertRequiredFilesExist(
  projectRoot: string,
  requireFiles: readonly string[] | undefined,
  hint: string | undefined,
  locale: RimLocale,
): void {
  if (requireFiles === undefined || requireFiles.length === 0) return;
  const realRoot = (realpathSync.native ?? realpathSync)(resolve(projectRoot));
  for (const reqFile of requireFiles) {
    const absReq = resolve(projectRoot, reqFile);
    if (!isPathWithinRoot(realRoot, absReq)) {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          `安全拦截: requireFiles 路径不可逃出项目根目录 (${reqFile})`,
          `Security error: requireFiles path must stay within project root (${reqFile})`,
        ),
      );
    }
    if (!existsSync(absReq)) {
      const hintText =
        hint !== undefined && hint.trim() !== ''
          ? hint.trim()
          : rimT(
              locale,
              '请先执行项目构建后再运行 rim',
              'build the project before running rim',
            );
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          `缺少前置构建产物 ${reqFile}, ${hintText}`,
          `Missing required build artifact ${reqFile}; ${hintText}`,
        ),
        { requireFile: reqFile, hint: hintText },
      );
    }
    const realReq = (realpathSync.native ?? realpathSync)(absReq);
    if (!isPathWithinRoot(realRoot, realReq)) {
      throw new RimError(
        'BRIDGE_FAILED',
        rimT(
          locale,
          `安全拦截: requireFiles 符号链接不可逃出项目根目录 (${reqFile})`,
          `Security error: requireFiles symlink must stay within project root (${reqFile})`,
        ),
      );
    }
  }
}

async function startModuleBridge(
  projectRoot: string,
  bridge: BridgeConfig,
  entryPath: string,
  locale: RimLocale,
): Promise<RunningTarget> {
  if (bridge.entry === undefined || bridge.entry.trim() === '') {
    throw new RimError(
      'CONFIG_INVALID',
      rimT(
        locale,
        'module 桥接缺少 entry 文件路径',
        'Module bridge is missing entry file path',
      ),
    );
  }

  assertRequiredFilesExist(
    projectRoot,
    bridge.requireFiles,
    bridge.requireFilesHint,
    locale,
  );

  const safeEntry = assertPathWithinProject(projectRoot, bridge.entry, locale);
  let mod: Record<string, unknown>;
  try {
    mod = (await import(pathToFileURL(safeEntry).href)) as Record<
      string,
      unknown
    >;
  } catch (error) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `加载模块桥接失败 (${bridge.entry}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
        `Failed to load module bridge (${bridge.entry}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
      ),
      undefined,
      error,
    );
  }

  const resolved = await resolveModuleServer(mod, bridge, locale);
  if (resolved.customServer !== undefined) {
    const parsed = assertSafeHttpUrl(resolved.customServer.url, locale);
    const fullUrl =
      entryPath === '/'
        ? parsed.href
        : resolveSameOriginUrl(parsed.origin, entryPath, locale, 'path');
    return {
      url: fullUrl,
      origin: parsed.origin,
      mode: 'module',
      detail: `${bridge.entry} (${bridge.export ?? 'startRimServer'})`,
      isLocal: true,
      stop: resolved.customServer.stop,
    };
  }

  const server = await startFetchServer(resolved.fetch!, '127.0.0.1');
  let targetUrl: string;
  try {
    targetUrl = resolveSameOriginUrl(server.url, entryPath, locale, 'path');
  } catch (error) {
    await server.stop().catch(() => {});
    throw error;
  }
  return {
    url: targetUrl,
    origin: server.url,
    mode: 'module',
    detail: `${bridge.entry}${bridge.export !== undefined ? `#${bridge.export}` : ''}`,
    isLocal: true,
    stop: server.stop,
  };
}

/** 统一解析并启动目标站点桥接 (URL 直连 / 本地 local 配置 / 模块桥接 / 命令桥接 / 默认零配置静态服务) */
export async function startTargetBridge(options: {
  readonly projectRoot: string;
  readonly url?: string;
  readonly localOnly?: boolean;
  readonly path?: string;
  readonly bridge?: BridgeConfig;
  readonly local?: LocalServerConfig;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<RunningTarget> {
  const { projectRoot, locale, signal, fetchFn } = options;
  const entryPath = normalizeEntryPath(options.path);

  if (
    options.localOnly !== true &&
    options.url !== undefined &&
    options.url.trim() !== ''
  ) {
    const parsed = assertSafeHttpUrl(options.url.trim(), locale);
    const explicitPath = options.path?.trim();
    const resolvedUrl =
      explicitPath !== undefined && explicitPath !== ''
        ? resolveSameOriginUrl(parsed.origin, explicitPath, locale, 'path')
        : parsed.href;
    const isLocalHost =
      parsed.hostname === '127.0.0.1' ||
      parsed.hostname === 'localhost' ||
      parsed.hostname === '::1' ||
      parsed.hostname === '[::1]';
    return {
      url: resolvedUrl,
      origin: parsed.origin,
      mode: 'url',
      detail: resolvedUrl,
      isLocal: isLocalHost,
      stop: async () => {},
    };
  }

  // 优先执行 local.requireFiles 前置产物检查 (适用于任意本地桥接形态)
  assertRequiredFilesExist(
    projectRoot,
    options.local?.requireFiles,
    options.local?.requireFilesHint,
    locale,
  );

  let effectiveBridge: BridgeConfig | undefined =
    options.bridge ?? options.local?.bridge;
  let explicitPort: number | 'auto' | undefined = options.local?.port;
  if (
    effectiveBridge === undefined &&
    options.local?.startCommand !== undefined &&
    options.local.startCommand.length > 0
  ) {
    effectiveBridge = {
      type: 'command',
      argv: options.local.startCommand,
      readyPath: options.local.healthPath ?? entryPath,
      readyTimeoutMs: options.local.startupTimeoutMs ?? 15_000,
      ...(options.local.env !== undefined ? { env: options.local.env } : {}),
    };
  }

  const bridge: BridgeConfig = effectiveBridge ?? { type: 'auto' };

  if (bridge.type === 'module') {
    return await startModuleBridge(projectRoot, bridge, entryPath, locale);
  }
  if (bridge.type === 'command') {
    return await startCommandBridge({
      projectRoot,
      bridge,
      port: explicitPort,
      entryPath,
      locale,
      signal,
      fetchFn,
    });
  }
  if (bridge.type === 'static') {
    assertRequiredFilesExist(
      projectRoot,
      bridge.requireFiles,
      bridge.requireFilesHint,
      locale,
    );
    const dir = resolve(projectRoot, bridge.dir ?? 'dist');
    return await createStaticSiteServer({
      dir,
      basePath: bridge.basePath,
      spaFallback: bridge.spaFallback,
      entryPath,
      locale,
    });
  }

  const autoDir =
    bridge.dir !== undefined
      ? resolve(projectRoot, bridge.dir)
      : detectDefaultStaticDir(projectRoot);
  if (autoDir !== null && existsSync(join(autoDir, 'index.html'))) {
    return await createStaticSiteServer({
      dir: autoDir,
      basePath: bridge.basePath,
      spaFallback: bridge.spaFallback,
      entryPath,
      locale,
    });
  }

  throw new RimError(
    'TARGET_UNREACHABLE',
    rimT(
      locale,
      '未指定目标 URL, 且当前目录未检测到配置或含 index.html 的构建目录 (dist/web, dist, storybook-static, .vitepress/dist, build, out, public)。请传 URL、--serve-dir <dir> 或先运行 rim init',
      'No target URL provided and no config or static directory with index.html (dist/web, dist, storybook-static, .vitepress/dist, build, out, public) was detected. Pass a URL, --serve-dir <dir>, or run rim init',
    ),
  );
}

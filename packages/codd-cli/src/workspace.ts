/**
 * codd CLI 全局 XDG 目录与清单路径解析模块 (委托 `@iyowei/db-state`):
 * - 本地伴生锁模式 (默认): 清单与伴生锁锚定 `cwd` (或显式路径所在目录), 全局 `index.json` 自动同步于 XDG 状态目录;
 * - 裸名参数 (如 `codd mongodb-shared`): 优先匹配 `cwd` (`<name>` / `<name>.json`), 未命中再回退全局 `index.json` (多命中抛错列候选);
 * - `--global-only`: 零当前目录落盘, 锁存于 `<globalStateDir>/instances/<fp>.lock.json`, 部署包默认落 `<globalDataDir>/dist/`。
 */
import { statSync } from 'node:fs';
import { posix, win32 } from 'node:path';

import { type Locale, t } from '@iyowei/cli-i18n';
import { ConfigError } from '@iyowei/codd';
import {
  DbStateError,
  findManifestInGlobalIndex,
  resolveGlobalDataDir,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
} from '@iyowei/db-state';

export type WorkspaceScope = 'global' | 'local' | 'global-only';

export interface ResolveGlobalWorkspaceOptions {
  platform?: NodeJS.Platform;
  env?: Record<string, string | undefined>;
  homeDir?: string;
  locale?: Locale;
}

export interface ResolvedCliWorkspace {
  scope: WorkspaceScope;
  workDir: string;
  globalDir: string;
  globalStateDir: string;
  globalIndexFile: string;
  peerStateDir: string | null;
  localDir: string;
  globalOnly: boolean;
}

const WIN_DRIVE_ABS_RE = /^[A-Za-z]:[\\/]/;
const WIN_UNC_ABS_RE = /^[\\/]{2}(?![?.][\\/])[^\\/]+[\\/][^\\/]+/;

const isAbsoluteForPlatform = (
  value: string,
  platform: NodeJS.Platform,
): boolean =>
  platform === 'win32'
    ? WIN_DRIVE_ABS_RE.test(value) || WIN_UNC_ABS_RE.test(value)
    : value.startsWith('/');

const hasPathSeparator = (value: string, platform: NodeJS.Platform): boolean =>
  platform === 'win32' ? /[\\/]/.test(value) : value.includes('/');

const isExistingFile = (filePath: string): boolean => {
  try {
    return statSync(filePath).isFile();
  } catch {
    return false;
  }
};

const joinRawPath = (
  platform: NodeJS.Platform,
  base: string,
  ...parts: string[]
): string => {
  const sep = platform === 'win32' ? '\\' : '/';
  let out = base.replace(/[\\/]+$/, '');
  if (out === '' && platform !== 'win32') out = '/';
  for (const part of parts) {
    const clean = part.replace(/^[\\/]+|[\\/]+$/g, '');
    if (clean === '') continue;
    out = out === '/' ? `/${clean}` : `${out}${sep}${clean}`;
  }
  return out;
};

const wrapDbErr = <T>(fn: () => T): T => {
  try {
    return fn();
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
};

/** 解析全局数据目录 (`CODD_HOME` > XDG_DATA_HOME / LOCALAPPDATA) */
export const resolveGlobalWorkspaceDir = (
  opts: ResolveGlobalWorkspaceOptions = {},
): string => wrapDbErr(() => resolveGlobalDataDir('codd', opts));

/** 解析本次 CLI 执行的工作区与全局 XDG 状态上下文 */
export const resolveCliWorkspace = (opts: {
  local?: boolean;
  globalOnly?: boolean;
  cwd?: string;
  platform?: NodeJS.Platform;
  env?: Record<string, string | undefined>;
  homeDir?: string;
  locale?: Locale;
}): ResolvedCliWorkspace => {
  const platform = opts.platform ?? process.platform;
  const ops = platform === 'win32' ? win32 : posix;
  const localDir = opts.cwd
    ? ops.resolve(opts.cwd)
    : ops.resolve(process.cwd());
  const globalDir = resolveGlobalWorkspaceDir({
    platform,
    env: opts.env,
    homeDir: opts.homeDir,
    locale: opts.locale,
  });
  const globalStateDir = wrapDbErr(() =>
    resolveGlobalStateDir('codd', {
      platform,
      env: opts.env,
      homeDir: opts.homeDir,
      locale: opts.locale,
    }),
  );
  const peerStateDir = wrapDbErr(() =>
    resolvePeerToolStateDir('codd', {
      platform,
      env: opts.env,
      homeDir: opts.homeDir,
      locale: opts.locale,
    }),
  );
  const globalIndexFile = resolveGlobalIndexPath(globalStateDir, platform);
  const globalOnly = Boolean(opts.globalOnly);
  const scope: WorkspaceScope = globalOnly ? 'global-only' : 'local';
  return {
    scope,
    workDir: globalOnly ? globalDir : localDir,
    globalDir,
    globalStateDir,
    globalIndexFile,
    peerStateDir,
    localDir,
    globalOnly,
  };
};

/**
 * 解析命令行传入的清单路径 (§4.2.1 契约):
 * - 显式路径 (`./...`、`../...`、绝对路径或含路径分隔符): 严格相对 `cwd` 解析;
 * - 裸名参数 (如 `mongodb-shared`): 优先匹配 `cwd` (`<name>` / `<name>.json`),
 *   未命中再按全局 `index.json` 已登记的 `manifestPath` (按文件名或实例名) 回退查找 (多条命中则报错列候选)。
 */
export const resolveManifestLookupPath = (
  manifestPath: string | undefined,
  opts: {
    localDir: string;
    globalIndexFile?: string;
    platform?: NodeJS.Platform;
    locale?: Locale;
    exists?: (p: string) => boolean;
  },
): string | undefined => {
  if (manifestPath === undefined) return undefined;
  const platform = opts.platform ?? process.platform;
  const locale = opts.locale ?? 'zh';
  if (isAbsoluteForPlatform(manifestPath, platform)) return manifestPath;
  if (hasPathSeparator(manifestPath, platform)) {
    return joinRawPath(platform, opts.localDir, manifestPath);
  }

  const checkFile = opts.exists ?? isExistingFile;
  const inLocal = joinRawPath(platform, opts.localDir, manifestPath);
  if (checkFile(inLocal)) return inLocal;

  const hasJsonExt = manifestPath.toLowerCase().endsWith('.json');
  const withJson = `${manifestPath}.json`;
  if (!hasJsonExt) {
    const inLocalJson = joinRawPath(platform, opts.localDir, withJson);
    if (checkFile(inLocalJson)) return inLocalJson;
  }

  if (opts.globalIndexFile) {
    const lookup = wrapDbErr(() =>
      findManifestInGlobalIndex(
        opts.globalIndexFile!,
        'codd',
        manifestPath,
        locale,
      ),
    );
    if (lookup.kind === 'found') return lookup.manifestPath;
    if (lookup.kind === 'ambiguous') {
      const list = lookup.candidates
        .map((c) => `  - ${c.manifestPath} (${c.mode} · ${c.fingerprint})`)
        .join('\n');
      throw new ConfigError(
        t(
          locale,
          `全局索引中匹配到多份与 '${manifestPath}' 同名的清单, 请传入明确路径:\n${list}`,
          `Multiple manifests match '${manifestPath}' in the global index; pass an explicit path:\n${list}`,
        ),
      );
    }
  }

  return inLocal;
};

/** 解析 `-o / --out` 输出路径 (未指定且 `--global-only` 时默认 `<globalDataDir>/dist`) */
export const resolveCliOutDir = (
  rawOutDir: string | undefined,
  localDir: string,
  opts: {
    platform?: NodeJS.Platform;
    globalDir?: string;
    globalOnly?: boolean;
  } = {},
): string | undefined => {
  const platform = opts.platform ?? process.platform;
  if (rawOutDir !== undefined) {
    if (isAbsoluteForPlatform(rawOutDir, platform)) return rawOutDir;
    return joinRawPath(platform, localDir, rawOutDir);
  }
  if (opts.globalOnly && opts.globalDir) {
    return joinRawPath(platform, opts.globalDir, 'dist');
  }
  return undefined;
};

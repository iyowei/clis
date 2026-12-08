/**
 * 跨平台 XDG / Windows 全局数据与状态目录解析 (支持 `<TOOL>_STATE_HOME` / `<TOOL>_HOME` 隔离覆盖)。
 */
import { homedir } from 'node:os';
import { posix, win32 } from 'node:path';

import {
  DbStateError,
  type DbStateLocale,
  type DbToolId,
  dbLoc,
} from './types.ts';

export interface ResolveStateDirOptions {
  platform?: NodeJS.Platform;
  env?: Record<string, string | undefined>;
  homeDir?: string;
  locale?: DbStateLocale;
}

const WIN_DRIVE_ABS_RE = /^[A-Za-z]:[\\/]/;
const WIN_UNC_ABS_RE = /^[\\/]{2}(?![?.][\\/])[^\\/]+[\\/][^\\/]+/;
const WIN_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;

const isAbsoluteForPlatform = (
  value: string,
  platform: NodeJS.Platform,
): boolean =>
  platform === 'win32'
    ? WIN_DRIVE_ABS_RE.test(value) || WIN_UNC_ABS_RE.test(value)
    : value.startsWith('/');

const joinPlatform = (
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

const readEnvKey = (
  env: Record<string, string | undefined>,
  key: string,
  platform: NodeJS.Platform,
): string | undefined => {
  if (platform !== 'win32') return env[key];
  const direct = env[key];
  if (direct !== undefined) return direct;
  const upper = key.toUpperCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toUpperCase() === upper) return v;
  }
  return undefined;
};

const assertSafeEnvAbsPath = (
  envName: string,
  value: string,
  platform: NodeJS.Platform,
  locale?: DbStateLocale,
): string => {
  if (
    value.includes('\0') ||
    WIN_DEVICE_PREFIX_RE.test(value) ||
    !isAbsoluteForPlatform(value, platform)
  ) {
    throw new DbStateError(
      dbLoc(
        locale,
        `环境变量 ${envName} 必须为安全绝对路径, 当前为 '${value}'`,
        `Environment variable ${envName} must be a safe absolute path (got '${value}')`,
      ),
    );
  }
  return value.replace(/[\\/]+$/, '') || value;
};

export const peerToolOf = (tool: DbToolId): DbToolId =>
  tool === 'codd' ? 'redd' : 'codd';

/** 解析全局数据目录 (`<TOOL>_HOME` > POSIX `$XDG_DATA_HOME/<tool>` / Windows `%LOCALAPPDATA%\<tool>`) */
export function resolveGlobalDataDir(
  tool: DbToolId,
  opts: ResolveStateDirOptions = {},
): string {
  const platform = opts.platform ?? process.platform;
  const env = opts.env ?? process.env;
  const homeEnvName = `${tool.toUpperCase()}_HOME`;
  const explicit = readEnvKey(env, homeEnvName, platform)?.trim();
  if (explicit !== undefined && explicit !== '') {
    return assertSafeEnvAbsPath(homeEnvName, explicit, platform, opts.locale);
  }

  if (platform === 'win32') {
    const localAppData = readEnvKey(env, 'LOCALAPPDATA', platform)?.trim();
    if (
      localAppData &&
      !localAppData.includes('\0') &&
      !WIN_DEVICE_PREFIX_RE.test(localAppData) &&
      isAbsoluteForPlatform(localAppData, platform)
    ) {
      return joinPlatform(platform, localAppData, tool);
    }
    const userProfile =
      readEnvKey(env, 'USERPROFILE', platform)?.trim() ||
      opts.homeDir?.trim() ||
      homedir();
    return joinPlatform(platform, userProfile, 'AppData', 'Local', tool);
  }

  const xdgData = readEnvKey(env, 'XDG_DATA_HOME', platform)?.trim();
  if (xdgData && !xdgData.includes('\0') && xdgData.startsWith('/')) {
    return joinPlatform(platform, xdgData, tool);
  }
  const posixHome =
    readEnvKey(env, 'HOME', platform)?.trim() ||
    opts.homeDir?.trim() ||
    homedir();
  return joinPlatform(platform, posixHome, '.local', 'share', tool);
}

/**
 * 解析全局非敏感状态目录 (`index.json` 与 `--global-only` 锁目录):
 * `<TOOL>_STATE_HOME` > `<TOOL>_HOME/state` > POSIX `$XDG_STATE_HOME/<tool>` / Windows `%LOCALAPPDATA%\<tool>\state`。
 */
export function resolveGlobalStateDir(
  tool: DbToolId,
  opts: ResolveStateDirOptions = {},
): string {
  const platform = opts.platform ?? process.platform;
  const env = opts.env ?? process.env;
  const stateEnvName = `${tool.toUpperCase()}_STATE_HOME`;
  const explicitState = readEnvKey(env, stateEnvName, platform)?.trim();
  if (explicitState !== undefined && explicitState !== '') {
    return assertSafeEnvAbsPath(
      stateEnvName,
      explicitState,
      platform,
      opts.locale,
    );
  }

  const homeEnvName = `${tool.toUpperCase()}_HOME`;
  const explicitHome = readEnvKey(env, homeEnvName, platform)?.trim();
  if (explicitHome !== undefined && explicitHome !== '') {
    const cleanHome = assertSafeEnvAbsPath(
      homeEnvName,
      explicitHome,
      platform,
      opts.locale,
    );
    return joinPlatform(platform, cleanHome, 'state');
  }

  if (platform === 'win32') {
    const localAppData = readEnvKey(env, 'LOCALAPPDATA', platform)?.trim();
    if (
      localAppData &&
      !localAppData.includes('\0') &&
      !WIN_DEVICE_PREFIX_RE.test(localAppData) &&
      isAbsoluteForPlatform(localAppData, platform)
    ) {
      return joinPlatform(platform, localAppData, tool, 'state');
    }
    const userProfile =
      readEnvKey(env, 'USERPROFILE', platform)?.trim() ||
      opts.homeDir?.trim() ||
      homedir();
    return joinPlatform(
      platform,
      userProfile,
      'AppData',
      'Local',
      tool,
      'state',
    );
  }

  const xdgState = readEnvKey(env, 'XDG_STATE_HOME', platform)?.trim();
  if (xdgState && !xdgState.includes('\0') && xdgState.startsWith('/')) {
    return joinPlatform(platform, xdgState, tool);
  }
  const posixHome =
    readEnvKey(env, 'HOME', platform)?.trim() ||
    opts.homeDir?.trim() ||
    homedir();
  return joinPlatform(platform, posixHome, '.local', 'state', tool);
}

/** 解析同级另一数据库工具状态目录 (隔离测试未配置对端环境时不越界读宿主默认目录) */
export function resolvePeerToolStateDir(
  tool: DbToolId,
  opts: ResolveStateDirOptions = {},
): string | null {
  const platform = opts.platform ?? process.platform;
  const env = opts.env ?? process.env;
  const peer = peerToolOf(tool);
  const peerStateEnv = readEnvKey(
    env,
    `${peer.toUpperCase()}_STATE_HOME`,
    platform,
  )?.trim();
  const peerHomeEnv = readEnvKey(
    env,
    `${peer.toUpperCase()}_HOME`,
    platform,
  )?.trim();
  if (peerStateEnv || peerHomeEnv) {
    return resolveGlobalStateDir(peer, opts);
  }

  const curStateEnv = readEnvKey(
    env,
    `${tool.toUpperCase()}_STATE_HOME`,
    platform,
  )?.trim();
  const curHomeEnv = readEnvKey(
    env,
    `${tool.toUpperCase()}_HOME`,
    platform,
  )?.trim();
  if (!curStateEnv && !curHomeEnv) {
    return resolveGlobalStateDir(peer, opts);
  }
  if (curStateEnv) {
    const ops = platform === 'win32' ? win32 : posix;
    const cleanCur = curStateEnv.replace(/[\\/]+$/, '');
    if (ops.basename(cleanCur).toLowerCase() === tool) {
      return joinPlatform(platform, ops.dirname(cleanCur), peer);
    }
  }
  return null;
}

/** 推导 `index.json` 绝对路径 */
export function resolveGlobalIndexPath(
  stateDir: string,
  platform: NodeJS.Platform = process.platform,
): string {
  return joinPlatform(platform, stateDir, 'index.json');
}

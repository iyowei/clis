/**
 * 本地离线 SSH 配置用户解析与目标节点默认备份路径推导 (零子进程、零网络、零外部依赖)。
 * 按优先级提取远端登录用户: 显式 `user@host` / `-l user` > `~/.ssh/config` (支持 `Include` 与 `Host` 通配) > 本机默认登录用户。
 */
import {
  existsSync,
  readFileSync,
  readdirSync,
  realpathSync,
  statSync,
} from 'node:fs';
import { homedir, userInfo } from 'node:os';
import { dirname, isAbsolute, join, win32 } from 'node:path';

import { matchGlobPattern } from './glob-match.ts';
import { dedupeStackNameSegment } from './naming.ts';
import type { DbToolId } from './types.ts';

export type TargetNodeOs = 'linux' | 'macos' | 'windows';

const VALID_USER_RE = /^[A-Za-z0-9._-]+$/;
const SAFE_WIN_BACKUP_RE = /^[A-Za-z]:\\[A-Za-z0-9._\\-]+$/;

const SKIP_NEXT_ARG_FLAGS = new Set([
  '-p',
  '-i',
  '-F',
  '-J',
  '-L',
  '-R',
  '-D',
  '-W',
  '-b',
  '-c',
  '-E',
  '-e',
  '-m',
  '-O',
  '-Q',
  '-S',
  '-w',
  '-o',
]);
const MAX_SSH_CONFIG_BYTES = 1024 * 1024;
const CTRL_OR_BIDI_RE = /[\p{Cc}\p{Cf}]/u;
const SKIP_BOOL_FLAGS = /^-[46AaCfGgKkMNnqsTtVvXxYy]+$/;

const isValidRemoteUsername = (u: string | undefined | null): u is string =>
  typeof u === 'string' &&
  u.length > 0 &&
  u !== '.' &&
  u !== '..' &&
  VALID_USER_RE.test(u);

interface ParsedSshHints {
  explicitUser: string | null;
  hostAlias: string | null;
}

/** 从原始 `sshTarget` 字符串提取显式用户名与主机/别名 (容忍前置 `ssh` 与常见参数) */
export function parseSshTargetHints(rawSshTarget: string): ParsedSshHints {
  const trimmed = rawSshTarget.trim();
  if (!trimmed) return { explicitUser: null, hostAlias: null };

  const tokens = trimmed.split(/\s+/).filter(Boolean);
  let idx = tokens[0]?.toLowerCase() === 'ssh' ? 1 : 0;
  let explicitUser: string | null = null;
  let hostToken: string | null = null;

  while (idx < tokens.length) {
    const tok = tokens[idx]!;
    const nextTok = tokens[idx + 1];
    if (tok === '-l') {
      if (isValidRemoteUsername(nextTok)) explicitUser = nextTok;
      idx += 2;
      continue;
    }
    if (tok.startsWith('-l') && tok.length > 2) {
      const inlineUser = tok.slice(2);
      if (isValidRemoteUsername(inlineUser)) explicitUser = inlineUser;
      idx += 1;
      continue;
    }
    if (/^-p\d+$/.test(tok)) {
      idx += 1;
      continue;
    }
    if (SKIP_NEXT_ARG_FLAGS.has(tok) && nextTok !== undefined) {
      idx += 2;
      continue;
    }
    if (SKIP_BOOL_FLAGS.test(tok) || tok.startsWith('-')) {
      idx += 1;
      continue;
    }
    hostToken = tok;
    break;
  }

  if (!hostToken) return { explicitUser, hostAlias: null };
  const atIdx = hostToken.lastIndexOf('@');
  if (atIdx > 0) {
    const u = hostToken.slice(0, atIdx);
    const h = hostToken.slice(atIdx + 1);
    return {
      explicitUser: isValidRemoteUsername(u) ? u : explicitUser,
      hostAlias: h || null,
    };
  }
  return { explicitUser, hostAlias: hostToken };
}

/** OpenSSH `Host` 模式匹配 (支持 `*`/`?` 通配与 `!` 否定; 任一否定命中即排除) */
export function matchSshHostPatterns(
  host: string,
  patterns: readonly string[],
): boolean {
  let positiveMatched = false;
  for (const raw of patterns) {
    if (!raw) continue;
    const negated = raw.startsWith('!');
    const pat = negated ? raw.slice(1) : raw;
    if (!pat) continue;
    if (matchGlobPattern(pat, host, true)) {
      if (negated) return false;
      positiveMatched = true;
    }
  }
  return positiveMatched;
}

const splitSshConfigArgs = (raw: string): string[] => {
  const out: string[] = [];
  let cur = '';
  let quote: '"' | '' = '';
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i]!;
    if (quote === '"') {
      if (ch === '"') {
        quote = '';
      } else {
        cur += ch;
      }
      continue;
    }
    if (ch === '#') break;
    if (ch === '"') {
      quote = '"';
      continue;
    }
    if (/\s/.test(ch)) {
      if (cur.length > 0) {
        out.push(cur);
        cur = '';
      }
      continue;
    }
    cur += ch;
  }
  if (cur.length > 0) out.push(cur);
  return out;
};

const parseSshConfigLine = (
  rawLine: string,
): { keyword: string; args: string[] } | null => {
  const trimmed = rawLine.trim();
  if (!trimmed || trimmed.startsWith('#')) return null;

  // OpenSSH accepts either `Keyword value` or `Keyword=value`
  const m = /^([A-Za-z][A-Za-z0-9]*)(?:\s*=\s*|\s+)(.+)$/.exec(trimmed);
  if (!m) return null;
  const keyword = m[1]!.toLowerCase();
  const args = splitSshConfigArgs(m[2]!);
  if (args.length === 0) return null;
  return { keyword, args };
};

const expandIncludePattern = (
  pattern: string,
  sshDir: string,
  homeDir: string,
): string[] => {
  let expanded: string;
  if (pattern === '~') {
    expanded = homeDir;
  } else if (pattern.startsWith('~/')) {
    expanded = join(homeDir, pattern.slice(2));
  } else if (isAbsolute(pattern)) {
    expanded = pattern;
  } else {
    expanded = join(sshDir, pattern);
  }

  if (!expanded.includes('*') && !expanded.includes('?')) {
    return existsSync(expanded) ? [expanded] : [];
  }

  const parentDir = dirname(expanded);
  const filePattern = expanded.slice(
    parentDir.endsWith('/') || parentDir.endsWith('\\')
      ? parentDir.length
      : parentDir.length + 1,
  );
  // Only expand single-directory filename globs safely (skip recursive directory globs)
  if (
    parentDir.includes('*') ||
    parentDir.includes('?') ||
    !existsSync(parentDir)
  ) {
    return [];
  }

  try {
    return readdirSync(parentDir)
      .filter((name) => matchGlobPattern(filePattern, name, false))
      .sort((a, b) => a.localeCompare(b))
      .map((name) => join(parentDir, name));
  } catch {
    return [];
  }
};

const scanIncludeArgs = (opts: {
  args: readonly string[];
  hostAlias: string;
  sshDir: string;
  homeDir: string;
  visited: Set<string>;
  depth: number;
  maxDepth: number;
}): string | null => {
  for (const pat of opts.args) {
    for (const incPath of expandIncludePattern(
      pat,
      opts.sshDir,
      opts.homeDir,
    )) {
      const found = scanSshConfigFile({
        filePath: incPath,
        hostAlias: opts.hostAlias,
        sshDir: opts.sshDir,
        homeDir: opts.homeDir,
        visited: opts.visited,
        depth: opts.depth + 1,
        maxDepth: opts.maxDepth,
      });
      if (found !== null) return found;
    }
  }
  return null;
};

const scanSshConfigFile = (opts: {
  filePath: string;
  hostAlias: string;
  sshDir: string;
  homeDir: string;
  visited: Set<string>;
  depth: number;
  maxDepth: number;
}): string | null => {
  const { filePath, hostAlias, sshDir, homeDir, visited, depth, maxDepth } =
    opts;
  if (depth > maxDepth || !existsSync(filePath)) return null;

  let canonical: string;
  try {
    canonical = realpathSync(filePath);
  } catch {
    return null;
  }
  if (visited.has(canonical)) return null;
  visited.add(canonical);

  let content: string;
  try {
    const stat = statSync(canonical);
    if (
      stat.isSymbolicLink() ||
      !stat.isFile() ||
      stat.size > MAX_SSH_CONFIG_BYTES
    ) {
      return null;
    }
    content = readFileSync(canonical, 'utf8');
  } catch {
    return null;
  }

  // OpenSSH top-level directives before any Host/Match apply unconditionally
  let active = true;
  for (const rawLine of content.split(/\r?\n/)) {
    const parsed = parseSshConfigLine(rawLine);
    if (!parsed) continue;
    const { keyword, args } = parsed;

    if (keyword === 'host') {
      active = matchSshHostPatterns(hostAlias, args);
      continue;
    }
    if (keyword === 'match') {
      // Skip conditional Match blocks to avoid mis-attributing dynamic rules
      active = false;
      continue;
    }
    if (!active) continue;

    if (keyword === 'include') {
      const found = scanIncludeArgs({
        args,
        hostAlias,
        sshDir,
        homeDir,
        visited,
        depth,
        maxDepth,
      });
      if (found !== null) return found;
      continue;
    }
    if (keyword === 'user') {
      const candidate = args[0];
      if (isValidRemoteUsername(candidate)) return candidate;
    }
  }
  return null;
};

const isSafeAbsoluteHome = (p: string): boolean => {
  if (p === '' || p.includes('\0') || CTRL_OR_BIDI_RE.test(p)) return false;
  return isAbsolute(p) || /^[A-Za-z]:[\\/]/.test(p);
};

const resolveRuntimeHomeDir = (explicitHome?: string): string => {
  const candidate = (raw: string | undefined): string => {
    const trimmed = raw?.trim() ?? '';
    return isSafeAbsoluteHome(trimmed) ? trimmed : '';
  };
  if (explicitHome !== undefined) return candidate(explicitHome);
  if (process.platform === 'win32') {
    const winHome =
      candidate(process.env.USERPROFILE) || candidate(process.env.HOME);
    if (winHome !== '') return winHome;
    const fromWin = candidate(win32.isAbsolute(homedir()) ? homedir() : '');
    return fromWin;
  }
  const envHome = candidate(process.env.HOME);
  if (envHome !== '') return envHome;
  return candidate(homedir());
};

const detectLocalUsername = (explicitUser?: string): string | null => {
  if (isValidRemoteUsername(explicitUser)) return explicitUser;
  try {
    const u = userInfo().username;
    return isValidRemoteUsername(u) ? u : null;
  } catch {
    return null;
  }
};

/** 从本地 `~/.ssh/config` (含 `Include`) 按 OpenSSH 首匹配语义解析指定主机别名的 `User` */
export function resolveSshConfigUser(
  hostAlias: string,
  opts: { homeDir?: string; maxDepth?: number } = {},
): string | null {
  const cleanHost = hostAlias.trim();
  if (!cleanHost) return null;
  const homeDir = resolveRuntimeHomeDir(opts.homeDir);
  if (homeDir === '') return null;
  const sshDir = join(homeDir, '.ssh');
  const configPath = join(sshDir, 'config');
  return scanSshConfigFile({
    filePath: configPath,
    hostAlias: cleanHost,
    sshDir,
    homeDir,
    visited: new Set<string>(),
    depth: 0,
    maxDepth: opts.maxDepth ?? 5,
  });
}

export interface ResolveRemoteUserOptions {
  sshTarget?: string;
  targetOs: TargetNodeOs;
  localPlatform?: NodeJS.Platform;
  localUser?: string;
  homeDir?: string;
}

export interface ResolvedRemoteUser {
  user: string | null;
  source: 'ssh-explicit' | 'ssh-config' | 'local' | 'fallback';
}

/** 推导目标节点实际登录用户名 (显式 `user@` > `~/.ssh/config` > 本机登录用户) */
export function resolveTargetRemoteUser(
  opts: ResolveRemoteUserOptions,
): ResolvedRemoteUser {
  const localPlatform = opts.localPlatform ?? process.platform;
  const trimmedSsh = opts.sshTarget?.trim() ?? '';

  if (trimmedSsh) {
    const hints = parseSshTargetHints(trimmedSsh);
    if (hints.explicitUser) {
      return { user: hints.explicitUser, source: 'ssh-explicit' };
    }
    if (hints.hostAlias) {
      const cfgUser = resolveSshConfigUser(hints.hostAlias, {
        homeDir: opts.homeDir,
      });
      if (cfgUser) {
        return { user: cfgUser, source: 'ssh-config' };
      }
      // OpenSSH logs in as the current local username when ~/.ssh/config omits User
      const local = detectLocalUsername(opts.localUser);
      if (local && (opts.targetOs === 'linux' || local !== 'root')) {
        return { user: local, source: 'local' };
      }
    }
    return { user: null, source: 'fallback' };
  }

  const local = detectLocalUsername(opts.localUser);
  if (!local) return { user: null, source: 'fallback' };

  if (
    opts.targetOs === 'macos' &&
    localPlatform === 'darwin' &&
    local !== 'root'
  ) {
    return { user: local, source: 'local' };
  }
  if (opts.targetOs === 'linux' && localPlatform === 'linux') {
    return { user: local, source: 'local' };
  }
  if (
    opts.targetOs === 'windows' &&
    localPlatform === 'win32' &&
    local !== 'root'
  ) {
    return { user: local, source: 'local' };
  }
  return { user: null, source: 'fallback' };
}

export interface DefaultBackupDirOptions extends ResolveRemoteUserOptions {
  tool: DbToolId;
  instanceName: string;
}

/** 根据工具、目标 OS 与 SSH/本机登录用户推导最贴近真实环境的默认绝对备份路径 */
export function formatDefaultBackupDir(opts: DefaultBackupDirOptions): string {
  const localPlatform = opts.localPlatform ?? process.platform;
  const prefix = opts.tool === 'codd' ? 'mongo' : 'redis';
  const slug = dedupeStackNameSegment(prefix, opts.instanceName);
  const resolved = resolveTargetRemoteUser(opts);

  if (opts.targetOs === 'macos') {
    const user =
      resolved.user && resolved.user !== 'root' ? resolved.user : 'ops';
    return opts.tool === 'codd'
      ? `/Users/${user}/srv/backups`
      : `/Users/${user}/srv/backups/${slug}`;
  }

  if (opts.targetOs === 'windows') {
    if (!opts.sshTarget?.trim() && localPlatform === 'win32') {
      const candidate = `${resolveRuntimeHomeDir(opts.homeDir)}\\redd-backups\\${slug}`;
      if (SAFE_WIN_BACKUP_RE.test(candidate)) return candidate;
    }
    const user =
      resolved.user && resolved.user !== 'root' ? resolved.user : 'dev';
    return `C:\\Users\\${user}\\redd-backups\\${slug}`;
  }

  // targetOs === 'linux'
  if (resolved.user === 'root') {
    return opts.tool === 'codd'
      ? '/var/backups/mongo'
      : `/var/backups/redd/${slug}`;
  }
  if (resolved.user !== null) {
    return opts.tool === 'codd'
      ? `/home/${resolved.user}/srv/backups`
      : `/home/${resolved.user}/srv/backups/${slug}`;
  }
  return opts.tool === 'codd'
    ? '/home/ops/srv/backups'
    : `/var/backups/redd/${slug}`;
}

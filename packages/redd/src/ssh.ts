/**
 * SSH 连接串智能解析与目标服务器目录幂等计算工具。
 * 供 `validate-nodes.ts`、`generate.ts`、`emit-podman*.ts` 与 `redd-cli/wizard-steps.ts` 共用。
 * 安全约束: 拒绝 Shell 元字符及 `-F`/`-J` (防 rsync 跳转失效); 备份与栈目录计算严格幂等, 防同机多实例重名。
 */
import { posix, win32 } from 'node:path';

import { dedupeStackNameSegment } from '@iyowei/db-state';

import { type ReddLocale, loc } from './locale.ts';
import { ConfigError, type NodeOs, type ParsedSshTarget } from './types.ts';

const WIN_DRIVE_PATH_RE = /^[A-Za-z]:[\\/]/;

const isWindowsDrivePath = (p: string): boolean => WIN_DRIVE_PATH_RE.test(p);

/**
 * 从节点 `backupDir` 路径反推目标宿主家目录 (macOS 识别 `/Users/<user>`, Linux 识别 `/home/<user>` 与 `/root`,
 * Windows 识别 `<Drive>:\Users\<user>`, 拦截 `.`/`..` 段; 非家目录路径返回 `undefined`)。
 */
export const deriveRemoteHome = (
  backupDir: string,
  os: NodeOs,
): string | undefined => {
  if (os === 'windows') {
    const mWin = /^([A-Za-z]):[\\/]Users[\\/]([^\\/]+)(?:[\\/]|$)/i.exec(
      backupDir,
    );
    if (!mWin || mWin[2] === '.' || mWin[2] === '..') return undefined;
    return `${mWin[1]!.toUpperCase()}:\\Users\\${mWin[2]}`;
  }
  if (os === 'macos') {
    const m = /^\/Users\/([^/]+)(?:\/|$)/.exec(backupDir);
    if (!m || m[1] === '.' || m[1] === '..') return undefined;
    return `/Users/${m[1]}`;
  }
  const mHome = /^\/home\/([^/]+)(?:\/|$)/.exec(backupDir);
  if (mHome && mHome[1] !== '.' && mHome[1] !== '..') {
    return `/home/${mHome[1]}`;
  }
  if (backupDir === '/root' || backupDir.startsWith('/root/')) return '/root';
  return undefined;
};

/** 幂等计算目标服务器上的唯一实例备份目录 (防同机多实例重名冲突; 自动识别 POSIX 与 Windows 盘符风格) */
export const resolveServerBackupDir = (
  rawBackupDir: string,
  stackPrefix: string,
  name: string,
  fingerprint: string,
  nodeSuffix?: string,
): string => {
  const baseSeg = dedupeStackNameSegment(stackPrefix, name);
  const unitSlug = nodeSuffix
    ? `${baseSeg}-${fingerprint}-${nodeSuffix}`
    : `${baseSeg}-${fingerprint}`;

  const legacySlugs = new Set([
    baseSeg,
    `${stackPrefix}-${name}`,
    name,
    ...(nodeSuffix
      ? [
          `${baseSeg}-${nodeSuffix}`,
          `${stackPrefix}-${name}-${nodeSuffix}`,
          `${name}-${nodeSuffix}`,
        ]
      : []),
  ]);

  if (isWindowsDrivePath(rawBackupDir)) {
    const cleanWin = win32.normalize(rawBackupDir).replace(/[\\/]+$/, '');
    const baseWin = win32.basename(cleanWin);
    if (baseWin === unitSlug) return cleanWin;
    if (
      nodeSuffix &&
      (baseWin === `${baseSeg}-${fingerprint}` ||
        baseWin === `${stackPrefix}-${name}-${fingerprint}`)
    ) {
      return win32.join(win32.dirname(cleanWin), unitSlug);
    }
    if (!nodeSuffix && cleanWin.split('\\').includes(unitSlug)) {
      return cleanWin;
    }
    if (legacySlugs.has(baseWin)) {
      return win32.join(win32.dirname(cleanWin), unitSlug);
    }
    return win32.join(cleanWin, unitSlug);
  }

  const clean = posix.normalize(rawBackupDir).replace(/\/+$/, '') || '/';
  const base = posix.basename(clean);
  if (base === unitSlug) return clean;
  if (
    nodeSuffix &&
    (base === `${baseSeg}-${fingerprint}` ||
      base === `${stackPrefix}-${name}-${fingerprint}`)
  ) {
    return posix.join(posix.dirname(clean), unitSlug);
  }
  if (!nodeSuffix && clean.split('/').includes(unitSlug)) {
    return clean;
  }
  if (legacySlugs.has(base)) {
    return posix.join(posix.dirname(clean), unitSlug);
  }
  return posix.join(clean, unitSlug);
};

/** 幂等计算目标服务器上的唯一部署栈目录 (自动识别 POSIX 与 Windows 盘符风格) */
export const resolveServerStackDir = (
  rawStackDir: string | undefined,
  home: string,
  dirName: string,
  stackPrefix: string,
  name: string,
  fingerprint: string,
): string => {
  if (!rawStackDir) {
    if (isWindowsDrivePath(home)) {
      return win32.join(home, 'srv', 'stacks', dirName);
    }
    return posix.join(home, 'srv/stacks', dirName);
  }
  const baseSeg = dedupeStackNameSegment(stackPrefix, name);
  if (isWindowsDrivePath(rawStackDir)) {
    const cleanWin = win32.normalize(rawStackDir).replace(/[\\/]+$/, '');
    const baseWin = win32.basename(cleanWin);
    if (baseWin === dirName || cleanWin.split('\\').includes(dirName)) {
      return cleanWin;
    }
    if (
      baseWin === `${baseSeg}-${fingerprint}` ||
      baseWin === `${stackPrefix}-${name}-${fingerprint}` ||
      baseWin === baseSeg ||
      baseWin === `${stackPrefix}-${name}` ||
      baseWin === name
    ) {
      return win32.join(win32.dirname(cleanWin), dirName);
    }
    return win32.join(cleanWin, dirName);
  }
  const clean = posix.normalize(rawStackDir).replace(/\/+$/, '') || '/';
  const base = posix.basename(clean);
  if (base === dirName || clean.split('/').includes(dirName)) {
    return clean;
  }
  if (
    base === `${baseSeg}-${fingerprint}` ||
    base === `${stackPrefix}-${name}-${fingerprint}` ||
    base === baseSeg ||
    base === `${stackPrefix}-${name}` ||
    base === name
  ) {
    return posix.join(posix.dirname(clean), dirName);
  }
  return posix.join(clean, dirName);
};

const UNSUPPORTED_SSH_CONFIG_FLAGS = new Set(['-F', '-J']);
const SKIP_NEXT_ARG_FLAGS = new Set([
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
]);
const SKIP_BOOL_FLAGS = /^-[46AaCfGgKkMNnqsTtVvXxYy]+$/;
const SSH_TARGET_RE =
  /^(?:[A-Za-z0-9._-]+@)?[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/;

const parsePortValue = (
  rawPort: string,
  field: string,
  locale?: ReddLocale,
): number => {
  const p = Number(rawPort);
  if (!Number.isInteger(p) || p < 1 || p > 65535) {
    throw new ConfigError(
      loc(
        locale,
        `${field} 中的 SSH 端口号非法: '${rawPort}'`,
        `${field} has invalid SSH port: '${rawPort}'`,
      ),
    );
  }
  return p;
};

interface SshScanState {
  port?: number;
  identityFile?: string;
  explicitUser?: string;
  hosts: string[];
}

const isValidIdentityFilePath = (val: string): boolean => {
  if (val.startsWith('-') || !/^(?:~\/)?[A-Za-z0-9._/-]+$/.test(val)) {
    return false;
  }
  const segments = val.split('/');
  return !segments.includes('..');
};

const scanSshTokens = (
  tokens: string[],
  startIdx: number,
  field: string,
  locale?: ReddLocale,
): SshScanState => {
  const state: SshScanState = { hosts: [] };
  let idx = startIdx;

  while (idx < tokens.length) {
    const tok = tokens[idx]!;
    const nextTok = tokens[idx + 1];

    if (tok === '-p') {
      if (nextTok === undefined) {
        throw new ConfigError(
          loc(
            locale,
            `${field} 缺少 -p 端口号参数`,
            `${field} is missing a port value after -p`,
          ),
        );
      }
      state.port = parsePortValue(nextTok, field, locale);
      idx += 2;
      continue;
    }
    if (/^-p\d+$/.test(tok)) {
      state.port = parsePortValue(tok.slice(2), field, locale);
      idx += 1;
      continue;
    }
    if (tok === '-i') {
      if (nextTok === undefined || !isValidIdentityFilePath(nextTok)) {
        throw new ConfigError(
          loc(
            locale,
            `${field} 中的私钥路径格式非法: '${nextTok ?? ''}'`,
            `${field} has invalid identity file path: '${nextTok ?? ''}'`,
          ),
        );
      }
      state.identityFile = nextTok;
      idx += 2;
      continue;
    }
    if (tok === '-l') {
      if (
        nextTok === undefined ||
        nextTok.startsWith('-') ||
        !/^[A-Za-z0-9._-]+$/.test(nextTok)
      ) {
        throw new ConfigError(
          loc(
            locale,
            `${field} 中的登录用户名非法: '${nextTok ?? ''}'`,
            `${field} has invalid SSH username: '${nextTok ?? ''}'`,
          ),
        );
      }
      state.explicitUser = nextTok;
      idx += 2;
      continue;
    }
    if (
      UNSUPPORTED_SSH_CONFIG_FLAGS.has(tok) ||
      tok.startsWith('-F') ||
      tok.startsWith('-J')
    ) {
      throw new ConfigError(
        loc(
          locale,
          `${field} 不支持直接传递 ${tok.slice(0, 2)} 参数 (会导致 rsync 跳转或配置文件丢失), 请在 ~/.ssh/config 中配置主机别名后直接填写别名`,
          `${field} does not support passing ${tok.slice(0, 2)} directly (breaks rsync jump or config resolution); define a host alias in ~/.ssh/config instead`,
        ),
      );
    }
    if (SKIP_NEXT_ARG_FLAGS.has(tok) && nextTok !== undefined) {
      idx += 2;
      continue;
    }
    if (SKIP_BOOL_FLAGS.test(tok)) {
      idx += 1;
      continue;
    }
    if (tok.startsWith('-')) {
      throw new ConfigError(
        loc(
          locale,
          `${field} 包含不支持的参数 '${tok}', 请填写如 'ops@10.0.0.2' 或 SSH 主机别名`,
          `${field} contains unsupported SSH option '${tok}'; provide 'ops@10.0.0.2' or an SSH host alias`,
        ),
      );
    }
    state.hosts.push(tok);
    idx += 1;
  }
  return state;
};

const DISALLOWED_SSH_META_RE = /[;|`$&()<>'"\\]/;

const hasDisallowedSshChar = (value: string): boolean => {
  if (DISALLOWED_SSH_META_RE.test(value)) return true;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return false;
};

/** 智能提取用户输入的 SSH 连接串或命令, 拒绝 Shell 元字符与 `-F`/`-J` */
export const parseSshInput = (
  raw: string,
  field = 'sshTarget',
  locale?: ReddLocale,
): ParsedSshTarget => {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new ConfigError(
      loc(locale, `${field} 不能为空`, `${field} cannot be empty`),
    );
  }
  if (hasDisallowedSshChar(trimmed)) {
    throw new ConfigError(
      loc(
        locale,
        `${field} 包含非法特殊字符: '${raw}'`,
        `${field} contains disallowed special characters: '${raw}'`,
      ),
    );
  }

  const tokens = trimmed.split(/\s+/).filter(Boolean);
  const startIdx = tokens[0]?.toLowerCase() === 'ssh' ? 1 : 0;
  const scanned = scanSshTokens(tokens, startIdx, field, locale);

  if (scanned.hosts.length > 1) {
    throw new ConfigError(
      loc(
        locale,
        `${field} 只能包含单个 SSH 主机目标, 不允许附加远程命令或多余参数: '${scanned.hosts.slice(1).join(' ')}'`,
        `${field} must contain a single SSH host target without extra arguments or remote commands: '${scanned.hosts.slice(1).join(' ')}'`,
      ),
    );
  }
  const hostToken = scanned.hosts[0];
  if (!hostToken) {
    throw new ConfigError(
      loc(
        locale,
        `${field} 未识别到主机名或 IP, 请填写如 'ops@10.0.0.2' 或主机别名`,
        `${field} did not contain a recognizable host or IP (e.g. 'ops@10.0.0.2' or SSH alias)`,
      ),
    );
  }
  const target =
    scanned.explicitUser && !hostToken.includes('@')
      ? `${scanned.explicitUser}@${hostToken}`
      : hostToken;
  if (target.startsWith('-') || !SSH_TARGET_RE.test(target)) {
    throw new ConfigError(
      loc(
        locale,
        `${field} 目标地址格式非法: '${target}'`,
        `${field} has invalid target address: '${target}'`,
      ),
    );
  }

  const sshParts = ['ssh'];
  if (scanned.port && scanned.port !== 22) sshParts.push(`-p ${scanned.port}`);
  if (scanned.identityFile) sshParts.push(`-i ${scanned.identityFile}`);
  const hasExtraSshOpts = sshParts.length > 1;

  return {
    target,
    ...(scanned.port && scanned.port !== 22 ? { port: scanned.port } : {}),
    ...(scanned.identityFile ? { identityFile: scanned.identityFile } : {}),
    normalized: hasExtraSshOpts ? `${sshParts.join(' ')} ${target}` : target,
    rsyncRshFlag: hasExtraSshOpts ? `-e "${sshParts.join(' ')}" ` : '',
  };
};

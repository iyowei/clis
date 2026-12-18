/**
 * `redd top` 原始 Redis 协议文本解析与敏感信息脱敏工具 (100% 纯函数, 离线单测覆盖)。
 */
import type {
  RedisKeyspaceDbEntry,
  RedisPubsubChannelEntry,
  RedisSlowlogEntry,
  RedisTopRawClient,
  RedisTopRawCommandStat,
} from './top-types.ts';

const SENSITIVE_COMMANDS = new Set([
  'AUTH',
  'ACL',
  'CONFIG',
  'HELLO',
  'MIGRATE',
  'RESTORE',
]);

const escapeRegExp = (raw: string): string =>
  raw.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const REDIS_SHORT_SECRET_CONTEXT_RES = (
  raw: string,
  encoded: string,
): RegExp[] => {
  const alts =
    raw === encoded
      ? [raw]
      : [raw, encoded].sort((a, b) => b.length - a.length);
  const altExpr = alts.map(escapeRegExp).join('|');
  return [
    new RegExp(
      `((?:requirepass|password|passwd|pwd|REDISCLI_AUTH|--pass)\\b["']?\\s*[:=]?\\s*["']?)(?:${altExpr})(?=["'\\s,;&)]|$)`,
      'gi',
    ),
    new RegExp(`(\\bAUTH\\s+(?:\\S+\\s+)?)(?:${altExpr})(?=["'\\s]|$)`, 'gi'),
  ];
};

/** 脱敏 Redis URI 与运行期口令, 防止报错日志泄露密码 */
export const redactRedisSecrets = (
  text: string,
  secrets: readonly string[] = [],
): string => {
  let out = text.replace(/\b(rediss?:\/\/[^:/@\s]*):([^@\s]+)@/gi, '$1:***@');
  for (const s of secrets) {
    if (!s) continue;
    const encoded = encodeURIComponent(s);
    if (s.length >= 4) {
      out = out.replaceAll(s, '***');
      if (encoded !== s) out = out.replaceAll(encoded, '***');
    } else {
      for (const re of REDIS_SHORT_SECRET_CONTEXT_RES(s, encoded)) {
        out = out.replace(re, '$1***');
      }
    }
  }
  return out;
};

/** 脱敏慢查询中的敏感命令参数 (如 AUTH / ACL SETUSER / CONFIG SET) */
export const formatSafeSlowlogCommand = (parts: readonly string[]): string => {
  if (parts.length === 0) return '';
  const head = parts[0]!.toUpperCase();
  if (SENSITIVE_COMMANDS.has(head)) {
    const second = parts[1] ? ` ${parts[1]}` : '';
    return `${head}${second} <redacted>`;
  }
  const joined = parts.join(' ');
  return joined.length > 140 ? `${joined.slice(0, 137)}...` : joined;
};

export interface ParsedRedisInfo {
  kv: Record<string, string>;
  commandStats: RedisTopRawCommandStat[];
  keyspace: RedisKeyspaceDbEntry[];
}

/** 解析 `INFO` 响应 (同时提取 `cmdstat_*` 与 `db*` 键空间统计) */
export const parseRedisInfo = (raw: string): ParsedRedisInfo => {
  const kv: Record<string, string> = {};
  const commandStats: RedisTopRawCommandStat[] = [];
  const keyspace: RedisKeyspaceDbEntry[] = [];

  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith('#')) continue;
    const colon = trimmed.indexOf(':');
    if (colon <= 0) continue;
    const key = trimmed.slice(0, colon);
    const val = trimmed.slice(colon + 1);
    kv[key] = val;

    if (key.startsWith('cmdstat_')) {
      const cmd = key.slice('cmdstat_'.length);
      const callsM = /calls=(\d+)/.exec(val);
      const usecM = /usec=(\d+)/.exec(val);
      const perM = /usec_per_call=([\d.]+)/.exec(val);
      if (callsM) {
        commandStats.push({
          command: cmd,
          calls: Number(callsM[1]),
          usec: usecM ? Number(usecM[1]) : 0,
          usecPerCall: perM ? Number(perM[1]) : 0,
        });
      }
    } else if (/^db\d+$/.test(key)) {
      const keysM = /keys=(\d+)/.exec(val);
      const expM = /expires=(\d+)/.exec(val);
      const ttlM = /avg_ttl=(\d+)/.exec(val);
      keyspace.push({
        db: key,
        keys: keysM ? Number(keysM[1]) : 0,
        expires: expM ? Number(expM[1]) : 0,
        avgTtlMs: ttlM ? Number(ttlM[1]) : 0,
      });
    }
  }
  return { kv, commandStats, keyspace };
};

/** 解析 `CLIENT LIST` 每行键值对 */
export const parseRedisClientList = (raw: string): RedisTopRawClient[] => {
  const list: RedisTopRawClient[] = [];
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const fields: Record<string, string> = {};
    for (const token of trimmed.split(' ')) {
      const eq = token.indexOf('=');
      if (eq <= 0) continue;
      fields[token.slice(0, eq)] = token.slice(eq + 1);
    }
    if (!fields.id && !fields.addr) continue;
    list.push({
      id: fields.id ?? '',
      addr: fields.addr ?? '',
      user: fields.user ?? 'default',
      flags: fields.flags ?? '',
      sub: Number(fields.sub ?? 0) || 0,
      psub: Number(fields.psub ?? 0) || 0,
      ssub: Number(fields.ssub ?? 0) || 0,
      idle: Number(fields.idle ?? 0) || 0,
      cmd: fields.cmd ?? '',
      totMem: Number(fields['tot-mem'] ?? 0) || 0,
    });
  }
  return list;
};

/** 解析 `PUBSUB NUMSUB` 交替行 (`<channel>\n<count>\n`) */
export const parseRedisPubsubNumsub = (
  raw: string,
): RedisPubsubChannelEntry[] => {
  const lines = raw
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0);
  const map = new Map<string, number>();
  for (let i = 0; i + 1 < lines.length; i += 2) {
    const channel = lines[i]!;
    const count = Number(lines[i + 1]);
    if (Number.isFinite(count)) {
      map.set(channel, count);
    }
  }
  return [...map.entries()]
    .map(([channel, subscribers]) => ({ channel, subscribers }))
    .sort(
      (a, b) =>
        b.subscribers - a.subscribers || a.channel.localeCompare(b.channel),
    );
};

const unquoteRedisCliString = (raw: string): string => {
  const trimmed = raw.trim();
  if (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) {
    return trimmed.slice(1, -1).replaceAll('\\"', '"').replaceAll('\\\\', '\\');
  }
  return trimmed;
};

const extractInt = (line: string): number => {
  const m = /\(integer\)\s+(-?\d+)/.exec(line);
  return m ? Number(m[1]) : 0;
};

const parseSingleSlowlogEntry = (
  lines: readonly string[],
  startIdx: number,
  fieldIndent: number,
  id: number,
): { entry: RedisSlowlogEntry; nextIdx: number } => {
  let timestampSec = 0;
  let durationMicros = 0;
  const cmdParts: string[] = [];
  let clientAddr = '';
  let clientName = '';
  let inCmdArgs = false;
  let i = startIdx;

  while (i < lines.length && !/^\s*\d+\)\s+1\)\s+\(integer\)/.test(lines[i]!)) {
    const cur = lines[i]!;
    const leadSpaces = cur.length - cur.trimStart().length;
    if (inCmdArgs && leadSpaces > fieldIndent) {
      const subArg = /^\s+\d+\)\s+(".*")$/.exec(cur);
      if (subArg) cmdParts.push(unquoteRedisCliString(subArg[1]!));
      i += 1;
      continue;
    }
    inCmdArgs = false;
    const fieldMatch = /^\s*([2-6])\)\s+(.*)$/.exec(cur);
    if (!fieldMatch) {
      i += 1;
      continue;
    }
    const fnum = fieldMatch[1]!;
    const rest = fieldMatch[2]!;
    if (fnum === '2') timestampSec = extractInt(rest);
    else if (fnum === '3') durationMicros = extractInt(rest);
    else if (fnum === '4') {
      inCmdArgs = true;
      const arg1 = /^1\)\s+(.*)$/.exec(rest);
      if (arg1) cmdParts.push(unquoteRedisCliString(arg1[1]!));
    } else if (fnum === '5') clientAddr = unquoteRedisCliString(rest);
    else if (fnum === '6') clientName = unquoteRedisCliString(rest);
    i += 1;
  }

  return {
    entry: {
      id,
      timestampSec,
      durationMicros,
      command: formatSafeSlowlogCommand(cmdParts),
      clientAddr,
      clientName,
    },
    nextIdx: i,
  };
};

/** 解析 `redis-cli SLOWLOG GET N` 默认树状文本输出 (零依赖, 兼容 Redis 6/7/8) */
export const parseRedisSlowlogText = (raw: string): RedisSlowlogEntry[] => {
  const lines = raw.split(/\r?\n/);
  const entries: RedisSlowlogEntry[] = [];
  let i = 0;
  while (i < lines.length) {
    const topMatch = /^(\s*\d+\)\s+)1\)\s+\(integer\)\s+(-?\d+)/.exec(
      lines[i]!,
    );
    if (!topMatch) {
      i += 1;
      continue;
    }
    const { entry, nextIdx } = parseSingleSlowlogEntry(
      lines,
      i + 1,
      topMatch[1]!.length,
      Number(topMatch[2]),
    );
    entries.push(entry);
    i = nextIdx;
  }
  return entries;
};

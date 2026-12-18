/**
 * 极简零依赖 RESP2 TCP 客户端 (仅基于 `node:net`, 供 `redd top --uri` 与容器内直连使用)。
 * 支持 AUTH (Redis 6/7/8 ACL `AUTH user pass` 或单密码 `AUTH pass`)、多命令顺序流水线与超时/取消控制。
 */
import { createConnection } from 'node:net';

import {
  formatSafeSlowlogCommand,
  parseRedisClientList,
  parseRedisInfo,
  redactRedisSecrets,
} from './top-parser.ts';
import {
  type RedisPubsubChannelEntry,
  type RedisSlowlogEntry,
  RedisTopError,
  type RedisTopRawSample,
} from './top-types.ts';

export type RespValue = string | number | null | RespValue[];

/** RESP2 解析安全上限: 防恶意/异常服务端栈溢出或内存耗尽 */
const MAX_RESP_DEPTH = 32;
const MAX_RESP_ARRAY_ELEMENTS = 100_000;
const MAX_RESP_LINE_BYTES = 1024 * 1024;
/** 单次采样 socket 接收缓冲上限 (16 MiB) */
export const MAX_RESP_BUFFER_BYTES = 16 * 1024 * 1024;

const encodeRespCommand = (args: readonly string[]): Buffer => {
  const parts: Buffer[] = [Buffer.from(`*${args.length}\r\n`, 'utf8')];
  for (const arg of args) {
    const b = Buffer.from(arg, 'utf8');
    parts.push(Buffer.from(`$${b.length}\r\n`, 'utf8'), b, Buffer.from('\r\n'));
  }
  return Buffer.concat(parts);
};

interface ParseOutcome {
  ok: boolean;
  value?: RespValue;
  error?: string;
  nextOffset: number;
}

const findCrlf = (buf: Buffer, start: number): number => {
  for (let i = start; i + 1 < buf.length; i += 1) {
    if (buf[i] === 13 && buf[i + 1] === 10) return i;
  }
  return -1;
};

/** 增量解析单个 RESP2 值 (不完整时返回 `ok: false`, 由调用方等待更多 TCP 字节) */
export const tryParseRespValue = (
  buf: Buffer,
  offset: number,
  depth = 0,
): ParseOutcome => {
  if (offset >= buf.length) return { ok: false, nextOffset: offset };
  if (depth > MAX_RESP_DEPTH) {
    return {
      ok: true,
      error: 'RESP nesting depth exceeded',
      nextOffset: offset,
    };
  }
  const prefix = String.fromCharCode(buf[offset]!);
  const lineEnd = findCrlf(buf, offset + 1);
  if (lineEnd === -1) {
    if (buf.length - offset > MAX_RESP_LINE_BYTES) {
      return {
        ok: true,
        error: 'RESP header line exceeds size limit',
        nextOffset: offset,
      };
    }
    return { ok: false, nextOffset: offset };
  }
  const header = buf.subarray(offset + 1, lineEnd).toString('utf8');

  if (prefix === '+') {
    return { ok: true, value: header, nextOffset: lineEnd + 2 };
  }
  if (prefix === '-') {
    return { ok: true, error: header, nextOffset: lineEnd + 2 };
  }
  if (prefix === ':') {
    const value = Number(header);
    if (header.trim() === '' || !Number.isFinite(value)) {
      return {
        ok: true,
        error: `Invalid RESP integer '${header.slice(0, 32)}'`,
        nextOffset: lineEnd + 2,
      };
    }
    return { ok: true, value, nextOffset: lineEnd + 2 };
  }
  if (prefix === '$') {
    const len = Number(header);
    if (len < 0) return { ok: true, value: null, nextOffset: lineEnd + 2 };
    if (header.trim() === '' || !Number.isInteger(len)) {
      return {
        ok: true,
        error: `Invalid RESP bulk length '${header.slice(0, 32)}'`,
        nextOffset: lineEnd + 2,
      };
    }
    if (len > MAX_RESP_BUFFER_BYTES) {
      return {
        ok: true,
        error: 'RESP bulk length exceeds size limit',
        nextOffset: lineEnd + 2,
      };
    }
    const bodyStart = lineEnd + 2;
    const bodyEnd = bodyStart + len;
    if (bodyEnd + 2 > buf.length) return { ok: false, nextOffset: offset };
    return {
      ok: true,
      value: buf.subarray(bodyStart, bodyEnd).toString('utf8'),
      nextOffset: bodyEnd + 2,
    };
  }
  if (prefix === '*') {
    const count = Number(header);
    if (count < 0) return { ok: true, value: null, nextOffset: lineEnd + 2 };
    if (header.trim() === '' || !Number.isInteger(count)) {
      return {
        ok: true,
        error: `Invalid RESP array length '${header.slice(0, 32)}'`,
        nextOffset: lineEnd + 2,
      };
    }
    if (count > MAX_RESP_ARRAY_ELEMENTS) {
      return {
        ok: true,
        error: 'RESP array length exceeds size limit',
        nextOffset: lineEnd + 2,
      };
    }
    const arr: RespValue[] = [];
    let cursor = lineEnd + 2;
    for (let i = 0; i < count; i += 1) {
      const item = tryParseRespValue(buf, cursor, depth + 1);
      if (!item.ok) return { ok: false, nextOffset: offset };
      if (item.error !== undefined) {
        return { ok: true, error: item.error, nextOffset: item.nextOffset };
      }
      arr.push(item.value ?? null);
      cursor = item.nextOffset;
    }
    return { ok: true, value: arr, nextOffset: cursor };
  }
  return {
    ok: true,
    error: `Unexpected RESP prefix '${prefix}'`,
    nextOffset: lineEnd + 2,
  };
};

interface TcpCommandClient {
  command: (args: readonly string[]) => Promise<RespValue>;
  close: () => void;
}

const connectRespClient = (opts: {
  host: string;
  port: number;
  timeoutMs: number;
  signal?: AbortSignal;
  secrets: readonly string[];
}): Promise<TcpCommandClient> =>
  new Promise<TcpCommandClient>((resolve, reject) => {
    if (opts.signal?.aborted) {
      reject(new RedisTopError('CANCELLED', 'Cancelled'));
      return;
    }
    const socket = createConnection({ host: opts.host, port: opts.port });
    let connected = false;
    let buffer: Buffer = Buffer.alloc(0);
    const waiters: Array<{
      res: (v: RespValue) => void;
      rej: (e: Error) => void;
    }> = [];

    const failAll = (err: Error): void => {
      while (waiters.length > 0) {
        waiters.shift()!.rej(err);
      }
    };
    const timer = setTimeout(() => {
      socket.destroy(
        new Error(`Redis TCP timed out after ${opts.timeoutMs}ms`),
      );
    }, opts.timeoutMs);
    timer.unref?.();

    const onAbort = (): void => {
      socket.destroy(new RedisTopError('CANCELLED', 'Cancelled'));
    };
    opts.signal?.addEventListener('abort', onAbort, { once: true });

    const cleanup = (): void => {
      clearTimeout(timer);
      opts.signal?.removeEventListener('abort', onAbort);
    };

    socket.on('data', (chunk: Buffer) => {
      if (buffer.length + chunk.length > MAX_RESP_BUFFER_BYTES) {
        const overflowErr = new RedisTopError(
          'PROBE_ERROR',
          `Redis RESP response exceeded ${MAX_RESP_BUFFER_BYTES} byte limit`,
        );
        cleanup();
        socket.destroy(overflowErr);
        if (!connected) reject(overflowErr);
        else failAll(overflowErr);
        return;
      }
      buffer = buffer.length === 0 ? chunk : Buffer.concat([buffer, chunk]);
      while (waiters.length > 0) {
        const parsed = tryParseRespValue(buffer, 0);
        if (!parsed.ok) break;
        buffer =
          parsed.nextOffset > 0 ? buffer.subarray(parsed.nextOffset) : buffer;
        const w = waiters.shift()!;
        if (parsed.error !== undefined) {
          w.rej(
            new RedisTopError(
              'PROBE_ERROR',
              redactRedisSecrets(parsed.error, opts.secrets),
            ),
          );
        } else {
          w.res(parsed.value ?? null);
        }
      }
    });

    socket.on('error', (err) => {
      cleanup();
      const wrapped =
        err instanceof RedisTopError
          ? err
          : new RedisTopError(
              'PROBE_ERROR',
              redactRedisSecrets(err.message, opts.secrets),
            );
      if (!connected) reject(wrapped);
      else failAll(wrapped);
    });

    socket.on('close', () => {
      cleanup();
      failAll(new RedisTopError('PROBE_ERROR', 'Redis TCP connection closed'));
    });

    socket.once('connect', () => {
      connected = true;
      resolve({
        command(args) {
          return new Promise<RespValue>((res, rej) => {
            waiters.push({ res, rej });
            socket.write(encodeRespCommand(args));
          });
        },
        close() {
          cleanup();
          socket.destroy();
        },
      });
    });
  });

const parseRespSlowlog = (raw: RespValue): RedisSlowlogEntry[] => {
  if (!Array.isArray(raw)) return [];
  const list: RedisSlowlogEntry[] = [];
  for (const row of raw) {
    if (!Array.isArray(row) || row.length < 4) continue;
    const cmdArr = Array.isArray(row[3])
      ? row[3].map((x) => String(x ?? ''))
      : [];
    list.push({
      id: Number(row[0] ?? 0) || 0,
      timestampSec: Number(row[1] ?? 0) || 0,
      durationMicros: Number(row[2] ?? 0) || 0,
      command: formatSafeSlowlogCommand(cmdArr),
      clientAddr: typeof row[4] === 'string' ? row[4] : '',
      clientName: typeof row[5] === 'string' ? row[5] : '',
    });
  }
  return list;
};

const collectTcpPubsub = async (
  client: TcpCommandClient,
): Promise<RedisPubsubChannelEntry[]> => {
  const pubsubChannels: RedisPubsubChannelEntry[] = [];
  try {
    const chs = await client.command(['PUBSUB', 'CHANNELS']);
    if (!Array.isArray(chs) || chs.length === 0) return pubsubChannels;
    const names = chs.map((c) => String(c ?? '')).filter((c) => c !== '');
    if (names.length === 0) return pubsubChannels;
    const numsub = await client.command(['PUBSUB', 'NUMSUB', ...names]);
    if (!Array.isArray(numsub)) return pubsubChannels;
    for (let i = 0; i + 1 < numsub.length; i += 2) {
      pubsubChannels.push({
        channel: String(numsub[i] ?? ''),
        subscribers: Number(numsub[i + 1] ?? 0) || 0,
      });
    }
  } catch {
    // ignore ACL restrictions
  }
  pubsubChannels.sort(
    (a, b) =>
      b.subscribers - a.subscribers || a.channel.localeCompare(b.channel),
  );
  return pubsubChannels;
};

/** 经直连 TCP RESP2 一次采集 Redis 监控全量原始数据 */
export const probeRedisOverTcp = async (opts: {
  host: string;
  port: number;
  username?: string;
  password?: string;
  timeoutMs: number;
  signal?: AbortSignal;
}): Promise<RedisTopRawSample> => {
  const secrets = opts.password ? [opts.password] : [];
  const client = await connectRespClient({
    host: opts.host,
    port: opts.port,
    timeoutMs: opts.timeoutMs,
    signal: opts.signal,
    secrets,
  });
  try {
    if (opts.password) {
      const authArgs = opts.username
        ? ['AUTH', opts.username, opts.password]
        : ['AUTH', opts.password];
      await client.command(authArgs);
    }
    const infoRaw = String(
      (await client.command([
        'INFO',
        'server',
        'memory',
        'stats',
        'clients',
        'commandstats',
        'persistence',
        'replication',
        'keyspace',
      ])) ?? '',
    );
    const parsedInfo = parseRedisInfo(infoRaw);

    let clientsRaw = '';
    try {
      clientsRaw = String((await client.command(['CLIENT', 'LIST'])) ?? '');
    } catch {
      // ACL without CLIENT LIST
    }

    const pubsubChannels = await collectTcpPubsub(client);

    let slowlog: RedisSlowlogEntry[] = [];
    try {
      const rawSlow = await client.command(['SLOWLOG', 'GET', '16']);
      slowlog = parseRespSlowlog(rawSlow);
    } catch {
      // ignore
    }

    return {
      info: parsedInfo.kv,
      commandStats: parsedInfo.commandStats,
      keyspace: parsedInfo.keyspace,
      clients: parseRedisClientList(clientsRaw),
      pubsubChannels,
      slowlog,
    };
  } finally {
    client.close();
  }
};

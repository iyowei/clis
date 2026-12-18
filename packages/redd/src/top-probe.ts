/**
 * `redd top` 跨平台安全探针执行层:
 * - Podman SSH 模式启用 `ControlMaster=auto` 并在远端 shell 内就地读取 `.env` / `.env.secrets`
 *   经 `podman exec -e REDISCLI_AUTH` 注入 (零密码跨网、零密码入 `argv`/`ps`);
 * - Podman 本地模式经 `child_process` env 注入 `REDISCLI_AUTH`;
 * - TCP 直连模式委托纯 TS `probeRedisOverTcp` (零外部二进制依赖)。
 */
import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

import { type ReddLocale, loc } from './locale.ts';
import {
  type ExecResult,
  resolveReddContainerBin,
  resolveReddSshBin,
  runReddExec,
} from './top-exec.ts';
import {
  parseRedisClientList,
  parseRedisInfo,
  parseRedisPubsubNumsub,
  parseRedisSlowlogText,
  redactRedisSecrets,
} from './top-parser.ts';
import { probeRedisOverTcp } from './top-resp.ts';
import {
  RedisTopError,
  type RedisTopRawSample,
  type RedisTopTarget,
} from './top-types.ts';
import type { ParsedSshTarget } from './types.ts';

const shellSingleQuote = (raw: string): string =>
  `'${raw.replaceAll("'", "'\\''")}'`;

const formatRemotePathExpr = (rawPath: string): string => {
  const clean = rawPath.replace(/\/+$/, '');
  if (clean.startsWith('~/')) {
    return `"$HOME"/${shellSingleQuote(clean.slice(2))}`;
  }
  return shellSingleQuote(clean);
};

const expandLocalTilde = (p: string): string => {
  if (!p.startsWith('~/')) return p;
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || homedir();
  return join(home, p.slice(2));
};

const readLocalEnvKey = (filePath: string, key: string): string | undefined => {
  if (!existsSync(filePath)) return undefined;
  try {
    for (const line of readFileSync(filePath, 'utf8').split(/\r?\n/)) {
      const trimmed = line.trim();
      if (!trimmed || trimmed.startsWith('#')) continue;
      const eq = trimmed.indexOf('=');
      if (eq <= 0 || trimmed.slice(0, eq).trim() !== key) continue;
      let val = trimmed.slice(eq + 1).trim();
      if (
        (val.startsWith('"') && val.endsWith('"')) ||
        (val.startsWith("'") && val.endsWith("'"))
      ) {
        val = val.slice(1, -1);
      }
      return val;
    }
  } catch {
    return undefined;
  }
  return undefined;
};

/** 容器内单趟只读采集脚本 (零密码参数, 依赖环境 REDISCLI_AUTH) */
export const CONTAINER_PROBE_PUBSUB_BATCH_SIZE = 200;

export const CONTAINER_PROBE_SCRIPT = [
  'PORT="$1"',
  'USER="$2"',
  'echo "===REDD_TOP_SECTION:INFO==="',
  'redis-cli --no-auth-warning -p "$PORT" --user "$USER" INFO server memory stats clients commandstats persistence replication keyspace',
  'echo "===REDD_TOP_SECTION:CLIENTS==="',
  'redis-cli --no-auth-warning -p "$PORT" --user "$USER" CLIENT LIST || true',
  'echo "===REDD_TOP_SECTION:PUBSUB==="',
  `redis-cli --no-auth-warning -p "$PORT" --user "$USER" --raw PUBSUB CHANNELS | { batch=0; set --; while IFS= read -r ch; do [ -n "$ch" ] || continue; set -- "$@" "$ch"; batch=$((batch + 1)); if [ "$batch" -ge ${CONTAINER_PROBE_PUBSUB_BATCH_SIZE} ]; then redis-cli --no-auth-warning -p "$PORT" --user "$USER" --raw PUBSUB NUMSUB "$@"; set --; batch=0; fi; done; if [ "$batch" -gt 0 ]; then redis-cli --no-auth-warning -p "$PORT" --user "$USER" --raw PUBSUB NUMSUB "$@"; fi; } || true`,
  'echo "===REDD_TOP_SECTION:SLOWLOG==="',
  'redis-cli --no-auth-warning -p "$PORT" --user "$USER" SLOWLOG GET 16 || true',
  'echo "===REDD_TOP_SECTION:END==="',
].join('\n');

/** 解析分段哨兵输出为 `RedisTopRawSample` */
export const parseReddProbeOutput = (
  stdout: string,
  locale?: ReddLocale,
): RedisTopRawSample => {
  const sections: Record<string, string[]> = {};
  let current: string | null = null;
  for (const line of stdout.split(/\r?\n/)) {
    const m = /^===REDD_TOP_SECTION:([A-Z]+)===$/.exec(line.trim());
    if (m) {
      current = m[1]!;
      if (current !== 'END') sections[current] = [];
      continue;
    }
    if (current && current !== 'END') {
      sections[current]!.push(line);
    }
  }
  const infoText = (sections.INFO ?? []).join('\n');
  if (!infoText.includes('redis_version:')) {
    throw new RedisTopError(
      'PARSE_ERROR',
      loc(
        locale,
        'Redis 探针未返回有效 INFO 响应 (请检查容器状态与 ACL 凭据)',
        'Redis probe returned no valid INFO payload (check container status and ACL credentials)',
      ),
    );
  }
  const parsedInfo = parseRedisInfo(infoText);
  return {
    info: parsedInfo.kv,
    commandStats: parsedInfo.commandStats,
    keyspace: parsedInfo.keyspace,
    clients: parseRedisClientList((sections.CLIENTS ?? []).join('\n')),
    pubsubChannels: parseRedisPubsubNumsub((sections.PUBSUB ?? []).join('\n')),
    slowlog: parseRedisSlowlogText((sections.SLOWLOG ?? []).join('\n')),
  };
};

const createSshControlSession = (
  sshTarget: ParsedSshTarget,
  locale?: ReddLocale,
) => {
  const sshBin = resolveReddSshBin();
  if (!sshBin) {
    throw new RedisTopError(
      'PROBE_ERROR',
      loc(
        locale,
        '本机未找到 ssh 可执行文件, 无法连接远端节点',
        'Could not find ssh executable on this machine',
      ),
    );
  }
  const controlDir = mkdtempSync(join(tmpdir(), 'rt-'));
  try {
    chmodSync(controlDir, 0o700);
  } catch {
    // ignore on Windows
  }
  const controlPath = join(controlDir, 's');
  const useMux = process.platform !== 'win32';
  let closed = false;

  const args = (): string[] => {
    const out = [
      '-o',
      'BatchMode=yes',
      '-o',
      'ConnectTimeout=8',
      '-o',
      'ServerAliveInterval=15',
    ];
    if (useMux) {
      out.push(
        '-o',
        'ControlMaster=auto',
        '-o',
        `ControlPath=${controlPath}`,
        '-o',
        'ControlPersist=60',
      );
    }
    if (sshTarget.port && sshTarget.port !== 22) {
      out.push('-p', String(sshTarget.port));
    }
    if (sshTarget.identityFile) {
      out.push('-i', sshTarget.identityFile);
    }
    return out;
  };

  return {
    run(remoteCmd: string, timeoutMs: number, signal?: AbortSignal) {
      return runReddExec({
        bin: sshBin,
        args: [...args(), sshTarget.target, remoteCmd],
        timeoutMs,
        signal,
      });
    },
    async close() {
      if (closed) return;
      closed = true;
      if (useMux) {
        try {
          spawnSync(
            sshBin,
            [
              '-o',
              `ControlPath=${controlPath}`,
              '-O',
              'exit',
              sshTarget.target,
            ],
            { stdio: 'ignore', timeout: 2_000 },
          );
        } catch {
          // ignore
        }
      }
      try {
        rmSync(controlDir, { recursive: true, force: true });
      } catch {
        // ignore
      }
    },
  };
};

const buildRemoteRedisShellCmd = (opts: {
  stackDir: string;
  containerName: string;
  podmanBin: string;
  port: number;
  adminUsername: string;
}): string => {
  const dirExpr = formatRemotePathExpr(opts.stackDir);
  const binExpr = shellSingleQuote(opts.podmanBin);
  const ctrExpr = shellSingleQuote(opts.containerName);
  const defPort = String(opts.port);
  const defUser = shellSingleQuote(opts.adminUsername);
  const inner = shellSingleQuote(CONTAINER_PROBE_SCRIPT);
  return [
    'set -eu',
    `DIR=${dirExpr}`,
    'read_kv() { [ -f "$1" ] && awk -F= -v k="$2" \'$1==k { sub(/^[^=]*=/, ""); gsub(/^[\\042\\047]|[\\042\\047]$/, ""); print; exit }\' "$1" || true; }',
    `R_PORT="$(read_kv "$DIR/.env" REDIS_PORT)"; [ -n "$R_PORT" ] || R_PORT=${defPort}`,
    `R_USER="$(read_kv "$DIR/.env" REDIS_ADMIN_USER)"; [ -n "$R_USER" ] || R_USER=${defUser}`,
    'REDISCLI_AUTH="$(read_kv "$DIR/.env.secrets" REDIS_ADMIN_PASSWORD)"',
    'export REDISCLI_AUTH',
    `exec ${binExpr} exec -e REDISCLI_AUTH ${ctrExpr} sh -eu -c ${inner} _ "$R_PORT" "$R_USER"`,
  ].join('\n');
};

export interface RedisTopProbeRunner {
  runSample: (
    timeoutMs: number,
    signal?: AbortSignal,
  ) => Promise<RedisTopRawSample>;
  close: () => Promise<void>;
}

/** 创建带连接复用的只读 Redis 探针执行器 */
export const createRedisTopProbeRunner = (
  target: RedisTopTarget,
  locale?: ReddLocale,
): RedisTopProbeRunner => {
  const tr = target.transport;
  const ssh =
    tr.kind === 'podman-ssh'
      ? createSshControlSession(tr.sshTarget, locale)
      : null;

  return {
    async runSample(timeoutMs, signal) {
      if (tr.kind === 'tcp') {
        return await probeRedisOverTcp({
          host: tr.host,
          port: tr.port,
          username: tr.username,
          password: tr.password,
          timeoutMs,
          signal,
        });
      }
      const secrets: string[] = [];
      let res: ExecResult;
      try {
        if (tr.kind === 'podman-ssh') {
          res = await ssh!.run(buildRemoteRedisShellCmd(tr), timeoutMs, signal);
        } else {
          const containerBin = resolveReddContainerBin(tr.podmanBin);
          if (!containerBin) {
            throw new RedisTopError(
              'PROBE_ERROR',
              loc(
                locale,
                '本机未找到 podman 或 docker 可执行文件',
                'Could not find podman or docker executable on this machine',
              ),
            );
          }
          const localDir = expandLocalTilde(tr.stackDir);
          const port =
            readLocalEnvKey(join(localDir, '.env'), 'REDIS_PORT') ??
            String(tr.port);
          const user =
            readLocalEnvKey(join(localDir, '.env'), 'REDIS_ADMIN_USER') ??
            tr.adminUsername;
          const pass =
            readLocalEnvKey(
              join(localDir, '.env.secrets'),
              'REDIS_ADMIN_PASSWORD',
            ) ??
            process.env.REDD_TOP_PASSWORD ??
            '';
          if (pass) secrets.push(pass);
          res = await runReddExec({
            bin: containerBin,
            args: [
              'exec',
              '-e',
              'REDISCLI_AUTH',
              tr.containerName,
              'sh',
              '-eu',
              '-c',
              CONTAINER_PROBE_SCRIPT,
              '_',
              port,
              user,
            ],
            env: { ...process.env, REDISCLI_AUTH: pass },
            timeoutMs,
            signal,
          });
        }
      } catch (err) {
        if (err instanceof RedisTopError) throw err;
        const msg = err instanceof Error ? err.message : String(err);
        throw new RedisTopError(
          'PROBE_ERROR',
          redactRedisSecrets(msg, secrets),
        );
      }
      if (res.code !== 0) {
        const detail = redactRedisSecrets(
          (res.stderr || res.stdout).trim(),
          secrets,
        );
        throw new RedisTopError(
          'PROBE_ERROR',
          loc(
            locale,
            `Redis 探针执行失败 (exit ${String(res.code)}): ${detail || '无详细输出'}`,
            `Redis probe failed (exit ${String(res.code)}): ${detail || 'no output'}`,
          ),
        );
      }
      return parseReddProbeOutput(res.stdout, locale);
    },
    async close() {
      if (ssh) await ssh.close();
    },
  };
};

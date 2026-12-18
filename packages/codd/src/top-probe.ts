/**
 * `codd top` 跨平台安全探针执行层:
 * - Podman SSH 模式启用 `ControlMaster=auto` 复用连接并在远端 shell 内就地读取 `.env` / `.env.secrets`
 *   (零密码跨网、零密码出现在 `argv`/`ps`、零 shell eval);
 * - Podman 本地模式经 `child_process` env 注入凭据;
 * - URI 直连模式通过 `CODD_TOP_URI` 环境变量喂给本地 `mongosh --nodb --quiet --file /dev/stdin`。
 */
import { spawn, spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { parseEnvSecretsText } from './migrate-codd-secrets.ts';
import {
  resolveContainerBinary,
  resolveLocalMongoBinary,
  resolveSshBinary,
} from './migrate-exec.ts';
import { redactMongoUris } from './migrate-uri.ts';
import {
  MONGO_TOP_INDEX_SCRIPT,
  MONGO_TOP_SENTINEL,
  MONGO_TOP_TICK_SCRIPT,
} from './top-scripts.ts';
import {
  MongoTopError,
  type MongoTopRawIndexScan,
  type MongoTopRawTick,
  type MongoTopTarget,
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
    const raw = readFileSync(filePath, 'utf8');
    for (const line of raw.split(/\r?\n/)) {
      const trimmed = line.trim();
      if (!trimmed || trimmed.startsWith('#')) continue;
      const eq = trimmed.indexOf('=');
      if (eq <= 0) continue;
      if (trimmed.slice(0, eq).trim() !== key) continue;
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

interface ExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
}

const execWithStdin = (opts: {
  bin: string;
  args: readonly string[];
  stdinData: string;
  env?: NodeJS.ProcessEnv;
  timeoutMs: number;
  signal?: AbortSignal;
}): Promise<ExecResult> =>
  new Promise<ExecResult>((resolve, reject) => {
    if (opts.signal?.aborted) {
      reject(new MongoTopError('CANCELLED', 'Cancelled'));
      return;
    }
    const child = spawn(opts.bin, [...opts.args], {
      env: opts.env ?? process.env,
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    const outChunks: Buffer[] = [];
    const errChunks: Buffer[] = [];
    let settled = false;
    let timedOut = false;

    const cleanup = (): void => {
      clearTimeout(timer);
      opts.signal?.removeEventListener('abort', onAbort);
    };
    const onAbort = (): void => {
      if (settled) return;
      settled = true;
      cleanup();
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
      reject(new MongoTopError('CANCELLED', 'Cancelled'));
    };
    opts.signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(() => {
      if (settled) return;
      timedOut = true;
      try {
        child.kill('SIGKILL');
      } catch {
        // ignore
      }
    }, opts.timeoutMs);
    timer.unref?.();

    child.stdout.on('data', (chunk: Buffer) => outChunks.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => errChunks.push(chunk));
    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    });
    child.on('close', (code) => {
      if (settled) return;
      settled = true;
      cleanup();
      if (timedOut) {
        reject(new Error(`Timed out after ${opts.timeoutMs}ms`));
        return;
      }
      resolve({
        code,
        stdout: Buffer.concat(outChunks).toString('utf8'),
        stderr: Buffer.concat(errChunks).toString('utf8'),
      });
    });

    child.stdin.on('error', () => {
      // ignore EPIPE if child exits early
    });
    child.stdin.end(opts.stdinData, 'utf8');
  });

/** 从探针标准输出提取带哨兵前缀的单行 JSON 载荷 */
export const parseMongoSentinelJson = <T>(
  stdout: string,
  locale?: CoddLocale,
): T => {
  const lines = stdout.split(/\r?\n/);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i]!;
    const idx = line.indexOf(MONGO_TOP_SENTINEL);
    if (idx === -1) continue;
    const raw = line.slice(idx + MONGO_TOP_SENTINEL.length).trim();
    try {
      return JSON.parse(raw) as T;
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      throw new MongoTopError(
        'PARSE_ERROR',
        loc(
          locale,
          `解析 MongoDB 探针 JSON 失败: ${detail}`,
          `Failed to parse MongoDB probe JSON: ${detail}`,
        ),
      );
    }
  }
  throw new MongoTopError(
    'PARSE_ERROR',
    loc(
      locale,
      'MongoDB 探针未输出结构化数据 (请确认容器已运行且 mongosh 可正常连接)',
      'MongoDB probe produced no structured payload (ensure container is running and mongosh can connect)',
    ),
  );
};

interface SshControlSession {
  run: (
    remoteCmd: string,
    stdinData: string,
    timeoutMs: number,
    signal?: AbortSignal,
  ) => Promise<ExecResult>;
  close: () => Promise<void>;
}

const createSshControlSession = (
  sshTarget: ParsedSshTarget,
  locale?: CoddLocale,
): SshControlSession => {
  const sshBin = resolveSshBinary();
  if (!sshBin) {
    throw new MongoTopError(
      'PROBE_ERROR',
      loc(
        locale,
        '本机未找到 ssh 可执行文件, 无法连接远端节点',
        'Could not find ssh executable on this machine',
      ),
    );
  }
  const controlDir = mkdtempSync(join(tmpdir(), 'ct-'));
  try {
    chmodSync(controlDir, 0o700);
  } catch {
    // Windows best-effort
  }
  const controlPath = join(controlDir, 's');
  const useControlMaster = process.platform !== 'win32';
  let closed = false;

  const baseArgs = (): string[] => {
    const args: string[] = [
      '-o',
      'BatchMode=yes',
      '-o',
      'ConnectTimeout=8',
      '-o',
      'ServerAliveInterval=15',
    ];
    if (useControlMaster) {
      args.push(
        '-o',
        'ControlMaster=auto',
        '-o',
        `ControlPath=${controlPath}`,
        '-o',
        'ControlPersist=60',
      );
    }
    if (sshTarget.port && sshTarget.port !== 22) {
      args.push('-p', String(sshTarget.port));
    }
    if (sshTarget.identityFile) {
      args.push('-i', sshTarget.identityFile);
    }
    return args;
  };

  return {
    run(remoteCmd, stdinData, timeoutMs, signal) {
      return execWithStdin({
        bin: sshBin,
        args: [...baseArgs(), sshTarget.target, remoteCmd],
        stdinData,
        timeoutMs,
        signal,
      });
    },
    async close() {
      if (closed) return;
      closed = true;
      if (useControlMaster) {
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

const buildRemotePodmanShellCmd = (opts: {
  stackDir: string;
  containerName: string;
  podmanBin: string;
  port: number;
  rootUsername: string;
}): string => {
  const dirExpr = formatRemotePathExpr(opts.stackDir);
  const binExpr = shellSingleQuote(opts.podmanBin);
  const containerExpr = shellSingleQuote(opts.containerName);
  const defaultPort = String(opts.port);
  const defaultUser = shellSingleQuote(opts.rootUsername);
  // 纯 awk 解析 KEY=VAL (零 shell eval), 凭据经 -e VAR (无值参数) 从远端进程环境继承进容器
  return [
    'set -eu',
    `DIR=${dirExpr}`,
    'read_kv() { [ -f "$1" ] && awk -F= -v k="$2" \'$1==k { sub(/^[^=]*=/, ""); gsub(/^[\\042\\047]|[\\042\\047]$/, ""); print; exit }\' "$1" || true; }',
    `CODD_TOP_PORT="$(read_kv "$DIR/.env" MONGO_PORT)"; [ -n "$CODD_TOP_PORT" ] || CODD_TOP_PORT=${defaultPort}`,
    `CODD_TOP_USER="$(read_kv "$DIR/.env" MONGO_INITDB_ROOT_USERNAME)"; [ -n "$CODD_TOP_USER" ] || CODD_TOP_USER=${defaultUser}`,
    'CODD_TOP_PASS="$(read_kv "$DIR/.env.secrets" MONGO_INITDB_ROOT_PASSWORD)"',
    'export CODD_TOP_PORT CODD_TOP_USER CODD_TOP_PASS',
    `exec ${binExpr} exec -i -e CODD_TOP_PORT -e CODD_TOP_USER -e CODD_TOP_PASS ${containerExpr} mongosh --nodb --quiet --file /dev/stdin`,
  ].join('\n');
};

export interface MongoTopProbeRunner {
  runTick: (
    timeoutMs: number,
    signal?: AbortSignal,
  ) => Promise<MongoTopRawTick>;
  runIndexScan: (
    timeoutMs: number,
    signal?: AbortSignal,
  ) => Promise<MongoTopRawIndexScan>;
  close: () => Promise<void>;
}

/** 创建带连接复用的只读 MongoDB 探针执行器 */
export const createMongoTopProbeRunner = (
  target: MongoTopTarget,
  locale?: CoddLocale,
): MongoTopProbeRunner => {
  const tr = target.transport;
  const sshSession =
    tr.kind === 'podman-ssh'
      ? createSshControlSession(tr.sshTarget, locale)
      : null;

  const runScript = async (
    script: string,
    timeoutMs: number,
    signal?: AbortSignal,
  ): Promise<string> => {
    const secretsToRedact: string[] = [];
    let res: ExecResult;
    try {
      if (tr.kind === 'podman-ssh') {
        const remoteCmd = buildRemotePodmanShellCmd(tr);
        res = await sshSession!.run(remoteCmd, script, timeoutMs, signal);
      } else if (tr.kind === 'podman-local') {
        const containerBin = resolveContainerBinary(tr.podmanBin);
        if (!containerBin) {
          throw new MongoTopError(
            'PROBE_ERROR',
            loc(
              locale,
              '本机未找到 podman 或 docker 可执行文件',
              'Could not find podman or docker executable on this machine',
            ),
          );
        }
        const localDir = expandLocalTilde(tr.stackDir);
        const envPort =
          readLocalEnvKey(join(localDir, '.env'), 'MONGO_PORT') ??
          String(tr.port);
        const envUser =
          readLocalEnvKey(
            join(localDir, '.env'),
            'MONGO_INITDB_ROOT_USERNAME',
          ) ?? tr.rootUsername;
        const secretsRaw = existsSync(join(localDir, '.env.secrets'))
          ? readFileSync(join(localDir, '.env.secrets'), 'utf8')
          : '';
        const rootPass =
          parseEnvSecretsText(secretsRaw).rootPassword ??
          process.env.CODD_TOP_PASSWORD ??
          '';
        if (rootPass) secretsToRedact.push(rootPass);
        res = await execWithStdin({
          bin: containerBin.bin,
          args: [
            'exec',
            '-i',
            '-e',
            'CODD_TOP_PORT',
            '-e',
            'CODD_TOP_USER',
            '-e',
            'CODD_TOP_PASS',
            tr.containerName,
            'mongosh',
            '--nodb',
            '--quiet',
            '--file',
            '/dev/stdin',
          ],
          stdinData: script,
          env: {
            ...process.env,
            CODD_TOP_PORT: envPort,
            CODD_TOP_USER: envUser,
            CODD_TOP_PASS: rootPass,
          },
          timeoutMs,
          signal,
        });
      } else {
        const mongoshBin = resolveLocalMongoBinary('mongosh');
        if (!mongoshBin) {
          throw new MongoTopError(
            'PROBE_ERROR',
            loc(
              locale,
              '使用 --uri 模式需要本机已安装 mongosh',
              'Using --uri mode requires local mongosh to be installed',
            ),
          );
        }
        secretsToRedact.push(tr.uri);
        res = await execWithStdin({
          bin: mongoshBin,
          args: ['--nodb', '--quiet', '--file', '/dev/stdin'],
          stdinData: script,
          env: { ...process.env, CODD_TOP_URI: tr.uri },
          timeoutMs,
          signal,
        });
      }
    } catch (err) {
      if (err instanceof MongoTopError) throw err;
      const raw = err instanceof Error ? err.message : String(err);
      throw new MongoTopError(
        'PROBE_ERROR',
        redactMongoUris(raw, secretsToRedact),
      );
    }

    if (res.code !== 0) {
      const detail = redactMongoUris(
        (res.stderr || res.stdout).trim(),
        secretsToRedact,
      );
      throw new MongoTopError(
        'PROBE_ERROR',
        loc(
          locale,
          `MongoDB 探针执行失败 (exit ${String(res.code)}): ${detail || '无详细输出'}`,
          `MongoDB probe failed (exit ${String(res.code)}): ${detail || 'no output'}`,
        ),
      );
    }
    return res.stdout;
  };

  return {
    async runTick(timeoutMs, signal) {
      const out = await runScript(MONGO_TOP_TICK_SCRIPT, timeoutMs, signal);
      return parseMongoSentinelJson<MongoTopRawTick>(out, locale);
    },
    async runIndexScan(timeoutMs, signal) {
      const out = await runScript(MONGO_TOP_INDEX_SCRIPT, timeoutMs, signal);
      return parseMongoSentinelJson<MongoTopRawIndexScan>(out, locale);
    },
    async close() {
      if (sshSession) await sshSession.close();
    },
  };
};

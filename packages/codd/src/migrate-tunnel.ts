/**
 * 高可靠 SSH 本地端口转发隧道管理器 (`ssh -L 127.0.0.1:<ephemeralPort>:<remoteHost>:<remotePort>`):
 * - 绑定随机可用本地 `127.0.0.1` 端口 (绝不硬编码);
 * - 强制附带 `-N -T -o ExitOnForwardFailure=yes -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -o ConnectTimeout=15`;
 * - 主动 TCP 探活确认本地端口真正就绪后再返回, 消除竞态 `ECONNREFUSED`;
 * - 接入 `CleanupManager`, 保证正常完成、异常或 `SIGINT`/`SIGTERM` 时彻底终止 SSH 子进程无僵尸残留。
 */
import { type ChildProcess, spawn } from 'node:child_process';
import { createConnection, createServer } from 'node:net';

import { type CoddLocale, loc } from './locale.ts';
import { type CleanupManager, resolveSshBinary } from './migrate-exec.ts';
import { MigrateError } from './migrate-types.ts';
import { redactMongoUris } from './migrate-uri.ts';
import { parseSshInput } from './ssh.ts';
import type { ParsedSshTarget } from './types.ts';

export interface SshTunnelHandle {
  readonly localHost: '127.0.0.1';
  readonly localPort: number;
  readonly remoteHost: string;
  readonly remotePort: number;
  readonly sshTarget: ParsedSshTarget;
  readonly pid?: number;
  close: () => Promise<void>;
}

/** 向操作系统内核申请随机空闲 `127.0.0.1` 端口并立即释放供 `ssh -L` 绑定 */
export const allocateEphemeralLoopbackPort = (): Promise<number> =>
  new Promise((resolve, reject) => {
    const srv = createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (addr === null || typeof addr === 'string') {
        srv.close();
        reject(new Error('Failed to allocate loopback port'));
        return;
      }
      const { port } = addr;
      srv.close((closeErr) => {
        if (closeErr) reject(closeErr);
        else resolve(port);
      });
    });
  });

/** 构造安全的 `ssh -L` 参数数组 (绝不经 Shell 拼接) */
export const buildSshTunnelArgs = (opts: {
  parsedSsh: ParsedSshTarget;
  localPort: number;
  remoteHost: string;
  remotePort: number;
}): string[] => {
  const { parsedSsh, localPort, remoteHost, remotePort } = opts;
  const formattedRemoteHost =
    remoteHost.includes(':') && !remoteHost.startsWith('[')
      ? `[${remoteHost}]`
      : remoteHost;
  const args: string[] = [
    '-N',
    '-T',
    '-o',
    'ExitOnForwardFailure=yes',
    '-o',
    'BatchMode=yes',
    '-o',
    'ServerAliveInterval=30',
    '-o',
    'ServerAliveCountMax=3',
    '-o',
    'ConnectTimeout=15',
  ];
  if (parsedSsh.port !== undefined) {
    args.push('-p', String(parsedSsh.port));
  }
  if (parsedSsh.identityFile !== undefined) {
    args.push('-i', parsedSsh.identityFile);
  }
  args.push(
    '-L',
    `127.0.0.1:${localPort}:${formattedRemoteHost}:${remotePort}`,
    '--',
    parsedSsh.target,
  );
  return args;
};

const probeTcpPortOnce = (
  port: number,
  connectTimeoutMs: number,
): Promise<boolean> =>
  new Promise((resolve) => {
    let settled = false;
    const done = (ok: boolean): void => {
      if (settled) return;
      settled = true;
      sock.destroy();
      resolve(ok);
    };
    const sock = createConnection({ host: '127.0.0.1', port });
    sock.setTimeout(connectTimeoutMs);
    sock.once('connect', () => done(true));
    sock.once('timeout', () => done(false));
    sock.once('error', () => done(false));
  });

const terminateChild = async (child: ChildProcess): Promise<void> => {
  if (child.exitCode !== null || child.signalCode !== null) return;
  try {
    child.kill('SIGTERM');
  } catch {
    return;
  }
  await Promise.race([
    new Promise<void>((resolve) => {
      if (child.exitCode !== null || child.signalCode !== null) {
        resolve();
        return;
      }
      child.once('exit', () => resolve());
    }),
    new Promise<void>((resolve) => setTimeout(resolve, 400)),
  ]);
  if (child.exitCode === null && child.signalCode === null) {
    try {
      child.kill('SIGKILL');
    } catch {
      // ignore
    }
  }
};

export interface OpenSshTunnelOptions {
  sshTarget: string | ParsedSshTarget;
  remoteHost: string;
  remotePort: number;
  cleanup?: CleanupManager;
  readyTimeoutMs?: number;
  locale?: CoddLocale;
  /** 测试依赖注入: 覆盖 ssh 二进制路径或端口探测 */
  sshBinOverride?: string;
  probePort?: (port: number) => Promise<boolean>;
}

/** 建立 SSH 本地转发隧道, 主动轮询确认转发端口就绪后返回可幂等关闭的句柄 */
export const openSshTunnel = async (
  opts: OpenSshTunnelOptions,
): Promise<SshTunnelHandle> => {
  const { locale, cleanup } = opts;
  if (cleanup?.cancelled) {
    throw new MigrateError(
      'CANCELLED',
      loc(locale, '迁移已取消', 'Migration cancelled'),
    );
  }
  const parsedSsh =
    typeof opts.sshTarget === 'string'
      ? parseSshInput(opts.sshTarget, 'sshTarget', locale)
      : opts.sshTarget;

  const sshBin = opts.sshBinOverride ?? resolveSshBinary();
  if (sshBin === null) {
    throw new MigrateError(
      'SSH_TUNNEL_FAILED',
      loc(
        locale,
        '未在系统标准路径或绝对 PATH 中找到 ssh 可执行文件',
        'ssh executable not found in standard locations or absolute PATH',
      ),
    );
  }

  const localPort = await allocateEphemeralLoopbackPort();
  const args = buildSshTunnelArgs({
    parsedSsh,
    localPort,
    remoteHost: opts.remoteHost,
    remotePort: opts.remotePort,
  });

  const child = spawn(sshBin, args, {
    shell: false,
    windowsHide: true,
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  const untrack = cleanup?.trackChild(child);

  let stderrBuf = '';
  let exited = false;
  let exitCode: number | null = null;
  let spawnErrMessage: string | null = null;

  child.stderr.setEncoding('utf8');
  child.stderr.on('data', (chunk: string) => {
    stderrBuf += chunk;
  });
  child.once('error', (err) => {
    spawnErrMessage = err.message;
    exited = true;
  });
  child.once('exit', (code) => {
    exitCode = code;
    exited = true;
  });

  let closed = false;
  const close = async (): Promise<void> => {
    if (closed) return;
    closed = true;
    await terminateChild(child);
    untrack?.();
  };
  const removeHook = cleanup?.addHook(close);

  const deadline = Date.now() + (opts.readyTimeoutMs ?? 20_000);
  const probe = opts.probePort ?? ((p: number) => probeTcpPortOnce(p, 250));

  while (Date.now() < deadline) {
    if (cleanup?.cancelled) {
      await close();
      removeHook?.();
      throw new MigrateError(
        'CANCELLED',
        loc(locale, '迁移已取消', 'Migration cancelled'),
      );
    }
    if (exited) {
      await close();
      removeHook?.();
      const rawReason =
        spawnErrMessage ??
        (stderrBuf.trim() || `exit code ${String(exitCode)}`);
      throw new MigrateError(
        'SSH_TUNNEL_FAILED',
        loc(
          locale,
          `SSH 隧道 (${parsedSsh.target} -> ${opts.remoteHost}:${opts.remotePort}) 启动失败: ${redactMongoUris(rawReason)}`,
          `SSH tunnel (${parsedSsh.target} -> ${opts.remoteHost}:${opts.remotePort}) failed to start: ${redactMongoUris(rawReason)}`,
        ),
      );
    }
    const ready = await probe(localPort);
    if (ready && !exited) {
      return {
        localHost: '127.0.0.1',
        localPort,
        remoteHost: opts.remoteHost,
        remotePort: opts.remotePort,
        sshTarget: parsedSsh,
        pid: child.pid,
        close: async () => {
          removeHook?.();
          await close();
        },
      };
    }
    await new Promise<void>((resolve) => setTimeout(resolve, 60));
  }

  await close();
  removeHook?.();
  const detail = redactMongoUris(stderrBuf.trim());
  throw new MigrateError(
    'SSH_TUNNEL_FAILED',
    loc(
      locale,
      `等待 SSH 隧道 (${parsedSsh.target} -> 127.0.0.1:${localPort}) 就绪超时${detail ? `: ${detail}` : ''}`,
      `Timed out waiting for SSH tunnel (${parsedSsh.target} -> 127.0.0.1:${localPort}) to become ready${detail ? `: ${detail}` : ''}`,
    ),
  );
};

/**
 * `codd migrate` 真实容器与临时 `sshd` 端到端集成测试共享夹具:
 * 统一封装随机端口申请、隔离临时 `sshd`、容器探测、健康等待、`.env` 解析与零残留核查。
 */
import { describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { resolveContainerBinary } from './migrate-exec.ts';

export const HAS_REAL_SSHD =
  process.platform !== 'win32' &&
  existsSync('/usr/sbin/sshd') &&
  existsSync('/usr/bin/ssh-keygen') &&
  existsSync('/usr/bin/ssh');

export const runCmd = (
  bin: string,
  args: readonly string[],
  timeout = 180_000,
) =>
  spawnSync(bin, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout,
  });

export const freePort = (): Promise<number> =>
  new Promise((res, rej) => {
    const srv = createServer();
    srv.on('error', rej);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close();
        rej(new Error('port alloc failed'));
        return;
      }
      const p = addr.port;
      srv.close((e) => (e ? rej(e) : res(p)));
    });
  });

export const detectContainerImages = (opts: {
  images: readonly string[];
  requirePodman?: boolean;
  allowPull?: boolean;
}): { runtime: 'podman' | 'docker'; bin: string } | null => {
  if (process.platform === 'win32') return null;
  const found = resolveContainerBinary();
  if (!found) return null;
  if (opts.requirePodman && found.runtime !== 'podman') return null;
  if (
    spawnSync(found.bin, ['info'], { stdio: 'ignore', timeout: 20_000 })
      .status !== 0
  ) {
    return null;
  }
  const hasAll = opts.images.every(
    (img) =>
      spawnSync(found.bin, ['image', 'inspect', img], {
        stdio: 'ignore',
        timeout: 20_000,
      }).status === 0,
  );
  return hasAll || opts.allowPull ? found : null;
};

export const detectPodmanSocketUri = (bin: string): string | undefined => {
  if (process.platform !== 'darwin') return undefined;
  const r = runCmd(
    bin,
    ['machine', 'inspect', '--format', '{{.ConnectionInfo.PodmanSocket.Path}}'],
    20_000,
  );
  const p = r.stdout.trim();
  return r.status === 0 && p && existsSync(p) ? `unix://${p}` : undefined;
};

export const parseDotEnvText = (content: string): Record<string, string> => {
  const out: Record<string, string> = {};
  for (const raw of content.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const eq = line.indexOf('=');
    if (eq !== -1) out[line.slice(0, eq).trim()] = line.slice(eq + 1).trim();
  }
  return out;
};

export const parseDotEnvFile = (envFile: string): Record<string, string> =>
  parseDotEnvText(readFileSync(envFile, 'utf8'));

export const listCoddMigTempEntries = (): string[] =>
  readdirSync(tmpdir()).filter(
    (n) => n.startsWith('codd-mig-') || n.startsWith('codd-migrate-stage-'),
  );

export const startEphemeralSshd = async (dir: string) => {
  const hostKey = join(dir, 'host_ed25519');
  const clientKey = join(dir, 'client_ed25519');
  expect(
    runCmd(
      '/usr/bin/ssh-keygen',
      ['-t', 'ed25519', '-N', '', '-f', hostKey],
      20_000,
    ).status,
  ).toBe(0);
  expect(
    runCmd(
      '/usr/bin/ssh-keygen',
      ['-t', 'ed25519', '-N', '', '-f', clientKey],
      20_000,
    ).status,
  ).toBe(0);
  const authKeys = join(dir, 'authorized_keys');
  copyFileSync(`${clientKey}.pub`, authKeys);
  chmodSync(authKeys, 0o600);
  const port = await freePort();
  const cfg = join(dir, 'sshd_config');
  writeFileSync(
    cfg,
    [
      `Port ${port}`,
      'ListenAddress 127.0.0.1',
      `HostKey ${hostKey}`,
      `AuthorizedKeysFile ${authKeys}`,
      'PasswordAuthentication no',
      'PubkeyAuthentication yes',
      'PermitRootLogin no',
      'StrictModes no',
      'UsePAM no',
      `PidFile ${join(dir, 'sshd.pid')}`,
      'AllowTcpForwarding yes',
    ].join('\n') + '\n',
  );
  const proc = spawn('/usr/sbin/sshd', ['-D', '-e', '-f', cfg], {
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  await new Promise<void>((r) => setTimeout(r, 400));
  const sshWrap = join(dir, 'ssh-noknown.sh');
  writeFileSync(
    sshWrap,
    '#!/bin/sh\nexec /usr/bin/ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$@"\n',
  );
  chmodSync(sshWrap, 0o755);
  return { port, clientKey, sshWrap, proc };
};

export const waitMongo44Ready = async (
  bin: string,
  ctr: string,
  user: string,
  pwd: string,
): Promise<void> => {
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const r = runCmd(
      bin,
      [
        'exec',
        ctr,
        'mongo',
        '--quiet',
        '-u',
        user,
        '-p',
        pwd,
        '--authenticationDatabase',
        'admin',
        '--eval',
        'db.adminCommand({ ping: 1 }).ok',
      ],
      20_000,
    );
    if (r.status === 0 && r.stdout.includes('1')) return;
    await new Promise<void>((r2) => setTimeout(r2, 1000));
  }
  throw new Error(`mongo:4.4 container ${ctr} did not become ready`);
};

export const waitMongoReady = async (
  bin: string,
  ctr: string,
  port: number,
  user: string,
  pwd: string,
): Promise<void> => {
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const tcp = runCmd(
      bin,
      [
        'exec',
        ctr,
        'bash',
        '-c',
        `[ ! -f /tmp/docker-entrypoint-temp-mongod.pid ] && exec 3<>/dev/tcp/127.0.0.1/${port}`,
      ],
      20_000,
    );
    if (tcp.status === 0) {
      const r = runCmd(
        bin,
        [
          'exec',
          '-e',
          'HOME=/tmp',
          '-e',
          `U=mongodb://${encodeURIComponent(user)}:${encodeURIComponent(pwd)}@127.0.0.1:${port}/admin?authSource=admin&directConnection=true`,
          ctr,
          'mongosh',
          '--nodb',
          '--quiet',
          '--eval',
          'if (!new Mongo(process.env.U).getDB("admin").runCommand({ping:1}).ok) quit(1)',
        ],
        20_000,
      );
      if (r.status === 0) return;
    }
    await new Promise<void>((r2) => setTimeout(r2, 1000));
  }
  throw new Error(`Container ${ctr} did not become ready`);
};

describe('migrate E2E 夹具纯函数自检', () => {
  test('parseDotEnvText 忽略注释与空行并保留值内等号', () => {
    expect(parseDotEnvText('# comment\n\nA=1\nB=x=y\n')).toEqual({
      A: '1',
      B: 'x=y',
    });
  });
});

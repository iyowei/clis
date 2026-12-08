/**
 * 真实 SSH 隧道 (`sshd`) 跨主机传输校验与副本集 `--oplog` 端到端集成测试:
 * - 真实本地临时 `sshd` 校验 `openSshTunnel` (`ssh -L`) 主动就绪、零僵尸回收与 `transferArchiveViaSshWithSha256` 逐字节 SHA-256 校验与清理;
 * - 真实 `mongo:7.0` 副本集 (`rs0` 对外宣告不可解析内部主机名 `mongo:27017`) 经 `--oplog` 完整迁移至 `mongo:9.0` 目标实例。
 */
import { afterAll, describe, expect, test } from 'bun:test';

import { type ChildProcess, spawn, spawnSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdtempSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { createConnection, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';

import { migrateDatabase } from './index.ts';
import {
  createCleanupManager,
  killChildGracefully,
  resolveContainerBinary,
} from './migrate-exec.ts';
import { computeFileSha256 } from './migrate-io.ts';
import { transferArchiveViaSshWithSha256 } from './migrate-remote-tools.ts';
import { openSshTunnel } from './migrate-tunnel.ts';

const HAS_REAL_SSHD =
  process.platform !== 'win32' &&
  existsSync('/usr/sbin/sshd') &&
  existsSync('/usr/bin/ssh-keygen') &&
  existsSync('/usr/bin/ssh');

const SOURCE_IMAGE = process.env.CODD_E2E_SOURCE_IMAGE?.trim() || 'mongo:7.0';
const TARGET_IMAGE = process.env.CODD_E2E_TARGET_IMAGE?.trim() || 'mongo:9.0';

const detectContainerEnv = (): {
  runtime: 'podman' | 'docker';
  bin: string;
} | null => {
  const found = resolveContainerBinary();
  if (!found) return null;
  const info = spawnSync(found.bin, ['info'], {
    stdio: 'ignore',
    timeout: 20_000,
  });
  if (info.status !== 0) return null;
  const hasImg = (img: string): boolean =>
    spawnSync(found.bin, ['image', 'inspect', img], {
      stdio: 'ignore',
      timeout: 20_000,
    }).status === 0;
  return hasImg(SOURCE_IMAGE) && hasImg(TARGET_IMAGE) ? found : null;
};

const CONTAINER_ENV = detectContainerEnv();

const freePort = (): Promise<number> =>
  new Promise((resolvePort, reject) => {
    const srv = createServer();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close();
        reject(new Error('port alloc failed'));
        return;
      }
      const p = addr.port;
      srv.close((err) => (err ? reject(err) : resolvePort(p)));
    });
  });

const startEphemeralSshd = async (dir: string) => {
  const hostKey = join(dir, 'host_ed25519');
  const clientKey = join(dir, 'client_ed25519');
  const gen1 = spawnSync(
    '/usr/bin/ssh-keygen',
    ['-t', 'ed25519', '-N', '', '-f', hostKey],
    { stdio: 'ignore', timeout: 20_000 },
  );
  const gen2 = spawnSync(
    '/usr/bin/ssh-keygen',
    ['-t', 'ed25519', '-N', '', '-f', clientKey],
    { stdio: 'ignore', timeout: 20_000 },
  );
  expect(gen1.status).toBe(0);
  expect(gen2.status).toBe(0);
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
  return { port, clientKey, proc };
};

const runCtr = (bin: string, args: readonly string[], timeout = 120_000) =>
  spawnSync(bin, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout,
  });

const waitPing = async (bin: string, ctr: string): Promise<void> => {
  const deadline = Date.now() + 60_000;
  while (Date.now() < deadline) {
    const p = runCtr(
      bin,
      [
        'exec',
        ctr,
        'mongosh',
        '--quiet',
        '--eval',
        'db.adminCommand({ping:1}).ok',
      ],
      20_000,
    );
    if (p.status === 0 && p.stdout.includes('1')) return;
    await new Promise<void>((r) => setTimeout(r, 500));
  }
  throw new Error(`Container ${ctr} did not become ready`);
};

describe('真实 SSHD 传输校验与 ssh -L 隧道集成测试', () => {
  const tempDirs: string[] = [];
  const activeProcs: ChildProcess[] = [];

  afterAll(async () => {
    for (const proc of activeProcs.splice(0)) {
      await killChildGracefully(proc);
    }
    for (const d of tempDirs.splice(0)) {
      rmSync(d, {
        recursive: true,
        force: true,
        maxRetries: 5,
        retryDelay: 50,
      });
    }
  }, 60_000);

  test.skipIf(!HAS_REAL_SSHD)(
    '真实 sshd 上验证 transferArchiveViaSshWithSha256 (0600 + SHA-256 逐字节一致 + 清理) 与 ssh -L 端口转发',
    async () => {
      const dir = mkdtempSync(join(tmpdir(), 'codd-real-sshd-'));
      tempDirs.push(dir);
      const sshd = await startEphemeralSshd(dir);
      activeProcs.push(sshd.proc);

      const archive = join(dir, 'payload.archive.gz');
      writeFileSync(archive, gzipSync(Buffer.from('real-ssh-sha256-payload')));
      const expectedSha = await computeFileSha256(archive);
      const cleanup = createCleanupManager();
      const extraSshArgs = [
        '-o',
        'StrictHostKeyChecking=no',
        '-o',
        'UserKnownHostsFile=/dev/null',
      ];

      try {
        const xfer = await transferArchiveViaSshWithSha256({
          sshTarget: {
            target: '127.0.0.1',
            port: sshd.port,
            identityFile: sshd.clientKey,
            normalized: `ssh -p ${sshd.port} -i ${sshd.clientKey} 127.0.0.1`,
            rsyncRshFlag: '',
          },
          localPath: archive,
          expectedSha256: expectedSha,
          cleanup,
          extraSshArgs,
        });
        expect(xfer.remoteSha256).toBe(expectedSha);
        expect(existsSync(xfer.remotePath)).toBe(true);
        expect((statSync(xfer.remotePath).mode % 0o1000).toString(8)).toBe(
          '600',
        );
        await xfer.cleanupRemote();
        expect(existsSync(xfer.remoteDir)).toBe(false);

        // 真实 TCP 回显服务 + 真实 ssh -L 隧道转发
        const echoSrv = createServer((sock) => sock.end('TUNNEL_OK\n'));
        await new Promise<void>((r) => echoSrv.listen(0, '127.0.0.1', r));
        const echoPort = (echoSrv.address() as { port: number }).port;
        try {
          const sshWrap = join(dir, 'ssh-noknown.sh');
          writeFileSync(
            sshWrap,
            '#!/bin/sh\nexec /usr/bin/ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$@"\n',
          );
          chmodSync(sshWrap, 0o755);
          const tunnel = await openSshTunnel({
            sshTarget: {
              target: '127.0.0.1',
              port: sshd.port,
              identityFile: sshd.clientKey,
              normalized: `ssh -p ${sshd.port} -i ${sshd.clientKey} 127.0.0.1`,
              rsyncRshFlag: '',
            },
            remoteHost: '127.0.0.1',
            remotePort: echoPort,
            cleanup,
            sshBinOverride: sshWrap,
          });
          const payload = await new Promise<string>((res, rej) => {
            let buf = '';
            const c = createConnection({
              host: tunnel.localHost,
              port: tunnel.localPort,
            });
            c.on('data', (chunk) => {
              buf += chunk.toString('utf8');
            });
            c.on('end', () => res(buf));
            c.on('error', rej);
          });
          expect(payload).toBe('TUNNEL_OK\n');
          const tPid = tunnel.pid!;
          await tunnel.close();
          let alive = true;
          try {
            process.kill(tPid, 0);
          } catch {
            alive = false;
          }
          expect(alive).toBe(false);
        } finally {
          echoSrv.close();
        }
      } finally {
        await cleanup.cleanupAll();
        cleanup.dispose();
      }
    },
    30_000,
  );
});

describe('真实副本集 --oplog 一致快照集成测试', () => {
  const activeContainers: string[] = [];

  afterAll(() => {
    if (CONTAINER_ENV) {
      for (const name of activeContainers.splice(0)) {
        runCtr(CONTAINER_ENV.bin, ['rm', '-f', name], 30_000);
      }
    }
  }, 60_000);

  test.skipIf(CONTAINER_ENV === null)(
    '真实副本集 mongo:7.0 (宣告不可解析内部主机名) -> mongo:9.0 --oplog 全量一致快照迁移',
    async () => {
      const bin = CONTAINER_ENV!.bin;
      const runId = Date.now().toString(36);
      const srcCtr = `codd-oplog-src-${runId}`;
      const dstCtr = `codd-oplog-dst-${runId}`;
      const srcPort = await freePort();
      const dstPort = await freePort();
      activeContainers.push(srcCtr, dstCtr);

      expect(
        runCtr(bin, [
          'run',
          '-d',
          '--name',
          srcCtr,
          '-p',
          `127.0.0.1:${srcPort}:27017`,
          SOURCE_IMAGE,
          'mongod',
          '--replSet',
          'rsOld',
          '--bind_ip_all',
        ]).status,
      ).toBe(0);
      expect(
        runCtr(bin, [
          'run',
          '-d',
          '--name',
          dstCtr,
          '-p',
          `127.0.0.1:${dstPort}:27017`,
          TARGET_IMAGE,
          'mongod',
          '--replSet',
          'rsNew',
          '--bind_ip_all',
        ]).status,
      ).toBe(0);

      await waitPing(bin, srcCtr);
      await waitPing(bin, dstCtr);

      // 源副本集刻意使用容器内不可从宿主机解析的 127.0.0.1:27017 (配合 directConnection=true 校验)
      runCtr(
        bin,
        [
          'exec',
          srcCtr,
          'mongosh',
          '--quiet',
          '--eval',
          'rs.initiate({_id:"rsOld", members:[{_id:0, host:"127.0.0.1:27017"}]})',
        ],
        20_000,
      );
      runCtr(
        bin,
        [
          'exec',
          dstCtr,
          'mongosh',
          '--quiet',
          '--eval',
          'rs.initiate({_id:"rsNew", members:[{_id:0, host:"127.0.0.1:27017"}]})',
        ],
        20_000,
      );
      for (let i = 0; i < 30; i += 1) {
        const s = runCtr(
          bin,
          [
            'exec',
            srcCtr,
            'mongosh',
            '--quiet',
            '--eval',
            'db.hello().isWritablePrimary',
          ],
          20_000,
        );
        const d = runCtr(
          bin,
          [
            'exec',
            dstCtr,
            'mongosh',
            '--quiet',
            '--eval',
            'db.hello().isWritablePrimary',
          ],
          20_000,
        );
        if (s.stdout.includes('true') && d.stdout.includes('true')) break;
        await new Promise<void>((r) => setTimeout(r, 500));
      }

      runCtr(
        bin,
        [
          'exec',
          srcCtr,
          'mongosh',
          '--quiet',
          '--eval',
          'const d = db.getSiblingDB("huso"); d.getCollection("invite codes").insertMany([{code:"O1"},{code:"O2"}]); d.getCollection("invite codes").createIndex({code:1},{name:"code_u",unique:true});',
        ],
        20_000,
      );

      const res = await migrateDatabase({
        source: {
          kind: 'uri',
          uri: `mongodb://127.0.0.1:${srcPort}/huso?directConnection=true`,
        },
        target: {
          kind: 'uri',
          uri: `mongodb://127.0.0.1:${dstPort}/huso?directConnection=true`,
        },
        mappings: [{ fromDb: 'huso', toDb: 'huso' }],
        oplog: true,
        tools: 'auto',
        toolsImage: TARGET_IMAGE,
        minFreeMb: 1,
        locale: 'en',
      });
      expect(res.ok).toBe(true);
      expect(res.preflight.sourceTopology).toBe('replica-set');
      expect(res.reconciled[0]!.ok).toBe(true);
      expect(res.reconciled[0]!.collections[0]!.actualDocs).toBe(2);
    },
    300_000,
  );
});

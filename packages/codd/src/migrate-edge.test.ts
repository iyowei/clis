/**
 * `codd migrate` 边界回归单元测试:
 * 覆盖 `--oplog` 全实例单次快照与未映射源库拦截、`--include` 零匹配拦截、`--exclude '*'` 安全跳过、
 * 编程 API 默认拒收 URI 内联密码、损坏导出归档 `INTEGRITY_FAILED`、顽固子进程 `SIGKILL` 升级与远端直导。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

import { generateBundle, parseMongoUri } from './index.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { openEndpointTunnels } from './migrate-connect.ts';
import { createCleanupManager } from './migrate-exec.ts';
import { computeFileSha256, spawnChecked } from './migrate-io.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
import { transferArchiveViaSshWithSha256 } from './migrate-remote-tools.ts';
import {
  MigrateError,
  type MigrateErrorCode,
  type MongoCollectionInfo,
} from './migrate-types.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const d = mkdtempSync(join(tmpdir(), 'codd-mig-edge-'));
  tempDirs.push(d);
  return d;
};

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 30_000);

const expectCode = async (
  fn: () => Promise<unknown>,
  code: MigrateErrorCode,
): Promise<MigrateError> => {
  try {
    await fn();
  } catch (e) {
    expect(e).toBeInstanceOf(MigrateError);
    expect((e as MigrateError).code).toBe(code);
    return e as MigrateError;
  }
  throw new Error(`Expected MigrateError(${code})`);
};

const setupManifest = (dir: string, appDbs: readonly string[]) => {
  const manifestPath = join(dir, 'deploy.json');
  writeFileSync(
    manifestPath,
    JSON.stringify({
      mode: 'single',
      name: 'edge',
      port: 27117,
      hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
      apps: appDbs.map((db) => ({ db, user: `${db}app` })),
      nodes: [{ os: 'linux', backupDir: '/var/backups/mongo' }],
    }),
  );
  generateBundle({
    workDir: dir,
    globalStateDir: join(dir, 'state'),
    manifestPath: 'deploy.json',
    templateDir: SOURCE_TEMPLATE_ROOT,
  });
  return {
    kind: 'codd-manifest' as const,
    manifestPath,
    workDir: dir,
    rootPassword: 'TestRootPassword123',
    appPasswords: Object.fromEntries(appDbs.map((db) => [db, `${db}Pass123`])),
  };
};

const sampleColl = (name: string): MongoCollectionInfo => ({
  name,
  type: 'collection',
  docCount: 2,
  options: {},
  indexes: [{ name: '_id_', v: 2, key: { _id: 1 } }],
});

const makeProbePayload = (opts: {
  version: string;
  setName: string | null;
  dbs: Record<string, MongoCollectionInfo[]>;
  allDatabaseNames?: string[];
}) => ({
  version: opts.version,
  hello: {
    setName: opts.setName,
    hosts: opts.setName ? ['n1:27017'] : [],
    msg: null,
    isWritablePrimary: true,
    secondary: false,
    primary: opts.setName ? 'n1:27017' : null,
  },
  ...(opts.allDatabaseNames ? { allDatabaseNames: opts.allDatabaseNames } : {}),
  databases: Object.fromEntries(
    Object.entries(opts.dbs).map(([db, collections]) => [
      db,
      { db, collections, dataSizeBytes: 100, storageSizeBytes: 100 },
    ]),
  ),
});

describe('--oplog 与空过滤保护回归测试', () => {
  test('--oplog 拦截未映射额外源库, 全库覆盖时仅导出/恢复 1 次且 nsArgs 为空数组', async () => {
    const dir = makeTempDir();
    const target = setupManifest(dir, ['huso', 'blog']);
    let dumps = 0;
    const restores: Array<{
      nsArgs: readonly string[];
      oplogReplay?: boolean;
    }> = [];
    let allDbs = ['admin', 'local', 'config', 'huso', 'blog', 'orphan_src'];

    const backend: ToolBackend = {
      info: { backend: 'local-bin' },
      requiresRemoteArchiveTransfer: false,
      async runMongoshJson<T>(req: {
        script: string;
        side: 'source' | 'target';
      }): Promise<T> {
        if (!req.script.includes('buildInfo')) {
          const db = req.script.includes('"blog"') ? 'blog' : 'huso';
          return { db, collections: [sampleColl('items')] } as T;
        }
        return (
          req.side === 'source'
            ? makeProbePayload({
                version: '7.0.14',
                setName: 'rsSrc',
                allDatabaseNames: allDbs,
                dbs: {
                  huso: [sampleColl('items')],
                  blog: [sampleColl('items')],
                },
              })
            : makeProbePayload({
                version: '9.0.8',
                setName: 'rs0',
                dbs: { huso: [], blog: [] },
              })
        ) as T;
      },
      async runMongodump(req) {
        dumps += 1;
        expect(req.oplog).toBe(true);
        expect(req.fromDb).toBeUndefined();
        writeFileSync(req.archivePath, gzipSync(Buffer.from('oplog-dump')));
        return { stderr: '' };
      },
      async runMongorestore(req) {
        restores.push({ nsArgs: req.nsArgs, oplogReplay: req.oplogReplay });
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        throw new Error('unused');
      },
    };

    const opts = {
      source: { kind: 'uri' as const, uri: 'mongodb://127.0.0.1:27017' },
      target,
      mappings: [
        { fromDb: 'huso', toDb: 'huso' },
        { fromDb: 'blog', toDb: 'blog' },
      ],
      oplog: true,
      minFreeMb: 1,
    };

    await expectCode(
      () => runMigratePipeline(opts, { resolveBackend: async () => backend }),
      'INVALID_ARGUMENT',
    );
    expect(dumps).toBe(0);

    allDbs = ['admin', 'local', 'config', 'huso', 'blog'];
    const okRes = await runMigratePipeline(opts, {
      resolveBackend: async () => backend,
    });
    expect(okRes.ok).toBe(true);
    expect(dumps).toBe(1);
    expect(restores).toHaveLength(1);
    expect(restores[0]!.oplogReplay).toBe(true);
    expect(restores[0]!.nsArgs).toEqual([]);
    expect(okRes.reconciled).toHaveLength(2);
  });

  test('--include 零匹配拦截; --exclude "*" 零集合安全跳过; 编程 API 默认拦截内联密码; 损坏导出报 INTEGRITY_FAILED', async () => {
    const dir = makeTempDir();
    const target = setupManifest(dir, ['links']);
    let restoreCalls = 0;
    let corruptDump = false;

    const backend: ToolBackend = {
      info: { backend: 'local-bin' },
      requiresRemoteArchiveTransfer: false,
      async runMongoshJson<T>(req: {
        script: string;
        side: 'source' | 'target';
      }): Promise<T> {
        if (!req.script.includes('buildInfo')) {
          return { db: 'links', collections: [] } as T;
        }
        return (
          req.side === 'source'
            ? makeProbePayload({
                version: '7.0.14',
                setName: null,
                dbs: { huso: [sampleColl('users')] },
              })
            : makeProbePayload({
                version: '9.0.8',
                setName: 'rs0',
                dbs: { links: [] },
              })
        ) as T;
      },
      async runMongodump(req) {
        writeFileSync(
          req.archivePath,
          corruptDump
            ? Buffer.from([0x1f, 0x8b, 0x08, 0x00, 0xde, 0xad])
            : gzipSync(Buffer.from('ok')),
        );
        return { stderr: '' };
      },
      async runMongorestore() {
        restoreCalls += 1;
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        throw new Error('unused');
      },
    };

    const base = {
      source: { kind: 'uri' as const, uri: 'mongodb://127.0.0.1:27017/huso' },
      target,
      mappings: [{ fromDb: 'huso', toDb: 'links' }],
      minFreeMb: 1,
    };

    await expectCode(
      () =>
        runMigratePipeline(
          {
            ...base,
            source: { kind: 'uri', uri: 'mongodb://u:secret@127.0.0.1/huso' },
          },
          { resolveBackend: async () => backend },
        ),
      'INSECURE_URI',
    );
    await expectCode(
      () =>
        runMigratePipeline(
          { ...base, include: ['nonexistent_coll'] },
          { resolveBackend: async () => backend },
        ),
      'INVALID_ARGUMENT',
    );
    const skipped = await runMigratePipeline(
      { ...base, exclude: ['*'] },
      { resolveBackend: async () => backend },
    );
    expect(skipped.ok).toBe(true);
    expect(restoreCalls).toBe(0);
    expect(skipped.transfers[0]!.sizeBytes).toBe(0);

    corruptDump = true;
    await expectCode(
      () => runMigratePipeline(base, { resolveBackend: async () => backend }),
      'INTEGRITY_FAILED',
    );
  });
});

describe('远端容器直导与顽固子进程 SIGKILL 升级回归测试', () => {
  test('remote-codd-container 远端直导走 runMongodumpRemote + 远端磁盘门禁 + 远端清理', async () => {
    const dir = makeTempDir();
    const target = setupManifest(dir, ['links']);
    let remoteDiskChecked = false;
    let remoteDumped = false;
    let remoteCleaned = false;

    const backend: ToolBackend = {
      info: {
        backend: 'remote-codd-container',
        toolsImage: 'mongo-tools:9.0.8',
        mongodumpVersion: '100.10.0',
      },
      requiresRemoteArchiveTransfer: true,
      async checkRemoteStagingDiskSpace() {
        remoteDiskChecked = true;
        return {
          location: 'remote-staging',
          pathOrLabel: 'ops@target:/tmp',
          availableBytes: 10 * 1024 * 1024 * 1024,
          requiredBytes: 1024,
          sufficient: true,
        };
      },
      async runMongoshJson<T>(req: {
        script: string;
        side: 'source' | 'target';
      }): Promise<T> {
        if (!req.script.includes('buildInfo')) {
          return { db: 'links', collections: [sampleColl('users')] } as T;
        }
        return (
          req.side === 'source'
            ? makeProbePayload({
                version: '7.0.14',
                setName: null,
                dbs: { huso: [sampleColl('users')] },
              })
            : makeProbePayload({
                version: '9.0.8',
                setName: 'rs0',
                dbs: { links: [] },
              })
        ) as T;
      },
      async runMongodump() {
        throw new Error('should use runMongodumpRemote');
      },
      async runMongodumpRemote() {
        remoteDumped = true;
        return {
          remotePath: '/tmp/codd-mig-abc/dump.archive.gz',
          sizeBytes: 2048,
          sha256: 'b'.repeat(64),
          stderr: '',
          cleanupRemote: async () => {
            remoteCleaned = true;
          },
        };
      },
      async runMongorestore(req) {
        expect(req.archivePath).toBe('/tmp/codd-mig-abc/dump.archive.gz');
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        throw new Error('unused');
      },
    };

    const res = await runMigratePipeline(
      {
        source: { kind: 'uri', uri: 'mongodb://10.0.0.5:27017/huso' },
        target,
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        minFreeMb: 1,
      },
      { resolveBackend: async () => backend },
    );
    expect(res.ok).toBe(true);
    expect(remoteDiskChecked).toBe(true);
    expect(remoteDumped).toBe(true);
    expect(remoteCleaned).toBe(true);
    expect(res.transfers[0]!.remoteSha256Matched).toBe(true);
  });

  test.skipIf(process.platform === 'win32')(
    'CleanupManager 取消时对忽略 SIGTERM 的顽固子进程升级 SIGKILL 零死锁',
    async () => {
      const dir = makeTempDir();
      const stubborn = join(dir, 'stubborn.sh');
      writeFileSync(
        stubborn,
        '#!/bin/sh\ntrap "" TERM\nwhile true; do sleep 1; done\n',
      );
      chmodSync(stubborn, 0o755);

      const ac = new AbortController();
      const cleanup = createCleanupManager(ac.signal);
      try {
        const timer = setTimeout(() => ac.abort(), 120);
        const res = await spawnChecked({
          bin: stubborn,
          args: [],
          cleanup,
          timeoutMs: 10_000,
        });
        clearTimeout(timer);
        expect(res.cancelled).toBe(true);
      } finally {
        await cleanup.cleanupAll();
        cleanup.dispose();
      }
    },
    15_000,
  );

  test('remote-codd-container 放行远端直达在线源 URI, 仅拦截回环或 --from-ssh 源; 取消传输抛 CANCELLED', async () => {
    const cleanup = createCleanupManager();
    const remoteBackend = {
      info: { backend: 'remote-codd-container' as const },
      requiresRemoteArchiveTransfer: true,
    } as never;
    const runOpen = (srcUri: string) => {
      const dstUri = 'mongodb://10.0.0.9:27117/links';
      const mappings = [{ fromDb: 'huso', toDb: 'links' }];
      return openEndpointTunnels({
        options: {
          source: { kind: 'uri', uri: srcUri },
          target: { kind: 'uri', uri: dstUri },
          mappings,
        },
        validated: {
          srcParsed: parseMongoUri(srcUri),
          dstParsed: parseMongoUri(dstUri),
          mappings,
        },
        backend: remoteBackend,
        cleanup,
        tunnels: [],
      });
    };
    try {
      const okTunnels = await runOpen('mongodb://10.0.0.5:27017/huso');
      expect(okTunnels.sourceTunnel).toBeUndefined();
      await expectCode(
        () => runOpen('mongodb://127.0.0.1:27017/huso'),
        'TOOLS_UNAVAILABLE',
      );
    } finally {
      cleanup.dispose();
    }

    const dir = makeTempDir();
    const localFile = join(dir, 'sample.archive.gz');
    writeFileSync(localFile, 'dummy-archive-bytes');
    const sha = await computeFileSha256(localFile);
    const ac = new AbortController();
    ac.abort();
    const cancelledCleanup = createCleanupManager(ac.signal);
    const sshTarget = {
      target: '127.0.0.1',
      normalized: '127.0.0.1',
      rsyncRshFlag: '',
    };
    try {
      await expectCode(
        () =>
          transferArchiveViaSshWithSha256({
            sshTarget,
            localPath: localFile,
            expectedSha256: sha,
            cleanup: cancelledCleanup,
            sshBinOverride: '/usr/bin/ssh',
          }),
        'CANCELLED',
      );
    } finally {
      cancelledCleanup.dispose();
    }
  });
});

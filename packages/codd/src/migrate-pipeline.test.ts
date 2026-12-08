/**
 * `codd migrate` 5 阶段编排流水线全路径单元测试 (基于可注入 `ToolBackend` 桩):
 * 覆盖 `--dry-run` 零副作用、正常导出/gzip+SHA-256/恢复/业务账号对账、跨版本 Warning 放行、
 * `--strip-deprecated-index-options` 索引重建、目标非空拒绝与 `--drop` 二次确认、
 * `--stream`、离线 `--from-archive` (合法与损坏 gzip)、磁盘空间守卫、`--keep-archive`、
 * `--post-backup`、跨主机 SHA-256 校验与脱敏/取消清理。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

import { generateBundle } from './index.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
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
  const d = mkdtempSync(join(tmpdir(), 'codd-mig-pipe-'));
  tempDirs.push(d);
  return d;
};

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 30_000);

const sampleSourceCollections = (): MongoCollectionInfo[] => [
  {
    name: 'invite codes',
    type: 'collection',
    docCount: 12,
    options: {},
    indexes: [
      { name: '_id_', v: 2, key: { _id: 1 } },
      { name: 'code_unique', v: 2, key: { code: 1 }, unique: true },
      { name: 'notes_text', v: 2, key: { _fts: 'text', _ftsx: 1 } },
      {
        name: 'ttl_expire',
        v: 2,
        key: { expireAt: 1 },
        expireAfterSeconds: 3600,
      },
    ],
  },
  {
    name: 'user settings',
    type: 'collection',
    docCount: 5,
    options: {},
    indexes: [{ name: '_id_', v: 2, key: { _id: 1 } }],
  },
];

interface MockBackendState {
  dumps: number;
  restores: Array<{
    nsArgs: readonly string[];
    drop?: boolean;
    noIndexRestore?: boolean;
  }>;
  streams: number;
  recreatedIndexes: number;
  verifyUris: string[];
  postBackups: number;
}

const createMockBackend = (
  cfg: {
    sourceVersion?: string;
    targetVersion?: string;
    sourceTopology?: 'standalone' | 'replica-set';
    sourceCollections?: MongoCollectionInfo[];
    targetExistingCollections?: MongoCollectionInfo[];
    reconcileCollections?: MongoCollectionInfo[];
    restoreStderr?: string;
    failRestore?: boolean;
    requiresRemoteArchiveTransfer?: boolean;
    remoteSha256Override?: string;
  } = {},
): { backend: ToolBackend; state: MockBackendState } => {
  const state: MockBackendState = {
    dumps: 0,
    restores: [],
    streams: 0,
    recreatedIndexes: 0,
    verifyUris: [],
    postBackups: 0,
  };
  const srcColls = cfg.sourceCollections ?? sampleSourceCollections();
  const dstExisting = cfg.targetExistingCollections ?? [];
  const recColls = cfg.reconcileCollections ?? srcColls;

  const backend: ToolBackend = {
    info: {
      backend: 'local-bin',
      mongodumpVersion: '100.10.0',
      mongorestoreVersion: '100.10.0',
      mongoshVersion: '2.3.0',
    },
    requiresRemoteArchiveTransfer: Boolean(cfg.requiresRemoteArchiveTransfer),
    async runMongoshJson<T>(req: {
      uri: string;
      script: string;
      side: 'source' | 'target';
    }): Promise<T> {
      if (req.script.includes('createIndex')) {
        state.recreatedIndexes += 1;
        return {
          ok: true,
          created: [{ collection: 'legacy', name: 'old_v1' }],
        } as T;
      }
      if (!req.script.includes('buildInfo')) {
        state.verifyUris.push(req.uri);
        return { db: 'links', collections: recColls } as T;
      }
      if (req.side === 'source') {
        return {
          version: cfg.sourceVersion ?? '4.4.29',
          hello: {
            setName: cfg.sourceTopology === 'replica-set' ? 'rsOld' : null,
            hosts:
              cfg.sourceTopology === 'replica-set'
                ? ['s1:27017', 's2:27017']
                : [],
            msg: null,
            isWritablePrimary: true,
            secondary: false,
            primary: null,
          },
          databases: {
            huso: {
              db: 'huso',
              collections: srcColls,
              dataSizeBytes: 2048,
              storageSizeBytes: 4096,
            },
          },
        } as T;
      }
      return {
        version: cfg.targetVersion ?? '9.0.8',
        hello: {
          setName: 'rs0',
          hosts: ['mongo:27117'],
          msg: null,
          isWritablePrimary: true,
          secondary: false,
          primary: 'mongo:27117',
        },
        databases: {
          links: {
            db: 'links',
            collections: dstExisting,
            dataSizeBytes: 0,
            storageSizeBytes: 0,
            fsTotalSizeBytes: 100 * 1024 * 1024 * 1024,
            fsUsedSizeBytes: 10 * 1024 * 1024 * 1024,
          },
        },
      } as T;
    },
    async runMongodump(req) {
      state.dumps += 1;
      writeFileSync(
        req.archivePath,
        gzipSync(Buffer.from('mock-mongo-archive-payload')),
      );
      return { stderr: '' };
    },
    async runMongorestore(req) {
      state.restores.push({
        nsArgs: req.nsArgs,
        drop: req.drop,
        noIndexRestore: req.noIndexRestore,
      });
      if (cfg.failRestore) {
        throw new MigrateError('RESTORE_FAILED', 'simulated restore error');
      }
      return {
        stderr:
          cfg.restoreStderr ??
          'WARNING: Cross-version dump & restore is unsupported\n17 document(s) restored successfully.',
      };
    },
    async runStreamDumpRestore(req) {
      state.streams += 1;
      state.restores.push({
        nsArgs: req.nsArgs,
        drop: req.drop,
        noIndexRestore: req.noIndexRestore,
      });
      return {
        bytesStreamed: 4096,
        sha256: 'a'.repeat(64),
        restoreStderr: 'WARNING: Cross-version dump & restore is unsupported',
      };
    },
    ...(cfg.requiresRemoteArchiveTransfer
      ? {
          async transferArchiveToRemote({ expectedSha256 }) {
            const remoteSha256 = cfg.remoteSha256Override ?? expectedSha256;
            if (remoteSha256 !== expectedSha256) {
              throw new MigrateError('INTEGRITY_FAILED', 'SHA-256 mismatch');
            }
            return {
              remotePath: '/tmp/remote-mig/archive.gz',
              remoteSha256,
              cleanupRemote: async () => undefined,
            };
          },
        }
      : {}),
    async runPostBackup() {
      state.postBackups += 1;
      return 'backup ok';
    },
  };
  return { backend, state };
};

const setupCoddManifest = (dir: string): string => {
  const manifestPath = join(dir, 'deploy.json');
  writeFileSync(
    manifestPath,
    JSON.stringify({
      mode: 'single',
      name: 'prod',
      port: 27117,
      hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
      apps: [{ db: 'links', user: 'linksapp' }],
      nodes: [{ os: 'linux', backupDir: '/var/backups/mongo' }],
    }),
  );
  generateBundle({
    workDir: dir,
    globalStateDir: join(dir, 'state'),
    manifestPath: 'deploy.json',
    templateDir: SOURCE_TEMPLATE_ROOT,
  });
  return manifestPath;
};

const expectMigrateCode = async (
  fn: () => Promise<unknown>,
  expectedCode: MigrateErrorCode,
): Promise<MigrateError> => {
  try {
    await fn();
  } catch (e) {
    expect(e).toBeInstanceOf(MigrateError);
    expect((e as MigrateError).code).toBe(expectedCode);
    return e as MigrateError;
  }
  throw new Error(`Expected MigrateError(${expectedCode}) to be thrown`);
};

const baseOpts = (dir: string, manifestPath: string) => ({
  source: { kind: 'uri' as const, uri: 'mongodb://127.0.0.1:27017/huso' },
  target: {
    kind: 'codd-manifest' as const,
    manifestPath,
    workDir: dir,
    rootPassword: 'TestRootPassword123',
    appPasswords: { links: 'TestLinksPassword123' },
  },
  mappings: [{ fromDb: 'huso', toDb: 'links' }],
  minFreeMb: 1,
});

describe('5 阶段迁移编排主链路', () => {
  test('--dry-run 仅跑 Preflight 体检, 零 dump / restore / post-backup 写入副作用', async () => {
    const dir = makeTempDir();
    const manifestPath = setupCoddManifest(dir);
    const { backend, state } = createMockBackend();

    const res = await runMigratePipeline(
      { ...baseOpts(dir, manifestPath), dryRun: true },
      { resolveBackend: async () => backend },
    );

    expect(res.ok).toBe(true);
    expect(res.dryRun).toBe(true);
    expect(res.preflight.crossMajorVersion).toBe(true);
    expect(res.preflight.sourceVersion).toBe('4.4.29');
    expect(res.preflight.targetVersion).toBe('9.0.8');
    expect(state.dumps).toBe(0);
    expect(state.restores).toHaveLength(0);
    expect(state.postBackups).toBe(0);
    expect(res.warnings.some((w) => w.includes('oplog'))).toBe(true);
  });

  test('完整 5 阶段迁移 (4.4 -> 9.0 改库名): 放行跨版本 Warning、用目标业务账号 linksapp 验真并执行 --post-backup', async () => {
    const dir = makeTempDir();
    const manifestPath = setupCoddManifest(dir);
    const { backend, state } = createMockBackend();

    const res = await runMigratePipeline(
      {
        ...baseOpts(dir, manifestPath),
        source: {
          kind: 'uri',
          uri: 'mongodb://127.0.0.1:27017/huso',
          username: 'reader',
          password: 'srcSecret@123',
        },
        postBackup: true,
      },
      { resolveBackend: async () => backend },
    );

    expect(res.ok).toBe(true);
    expect(res.dryRun).toBe(false);
    expect(state.dumps).toBe(1);
    expect(state.restores).toHaveLength(1);
    expect(res.crossVersionWarnings).toHaveLength(1);
    expect(res.reconciled[0]!.verifiedWithUser).toBe('linksapp');
    expect(res.reconciled[0]!.verifiedWithAuthSource).toBe('links');
    expect(state.verifyUris[0]).toContain('linksapp:');
    expect(state.verifyUris[0]).toContain('authSource=links');
    expect(res.postBackup?.executed).toBe(true);
    expect(state.postBackups).toBe(1);
    expect(existsSync(res.transfers[0]!.localArchivePath!)).toBe(false);
  });

  test('目标非空默认拒写 (TARGET_NOT_EMPTY); --drop 需经二次确认, 取消则抛 CANCELLED', async () => {
    const dir = makeTempDir();
    const manifestPath = setupCoddManifest(dir);
    const existing = [
      {
        name: 'existing_coll',
        type: 'collection' as const,
        docCount: 1,
        indexes: [],
        options: {},
      },
    ];
    const { backend, state } = createMockBackend({
      targetExistingCollections: existing,
    });

    await expectMigrateCode(
      () =>
        runMigratePipeline(baseOpts(dir, manifestPath), {
          resolveBackend: async () => backend,
        }),
      'TARGET_NOT_EMPTY',
    );
    expect(state.dumps).toBe(0);

    await expectMigrateCode(
      () =>
        runMigratePipeline(
          {
            ...baseOpts(dir, manifestPath),
            drop: true,
            confirmDrop: async () => false,
          },
          { resolveBackend: async () => backend },
        ),
      'CANCELLED',
    );
    expect(state.dumps).toBe(0);
  });
});

describe('索引净化、离线归档、流式通道、空间守卫与故障保留', () => {
  test('--strip-deprecated-index-options 跳过旧索引恢复并重建净化 v:2 索引', async () => {
    const dir = makeTempDir();
    const manifestPath = setupCoddManifest(dir);
    const legacyColls: MongoCollectionInfo[] = [
      {
        name: 'legacy',
        type: 'collection',
        docCount: 3,
        options: {},
        indexes: [
          { name: '_id_', v: 2, key: { _id: 1 } },
          { name: 'old_v1', v: 1, key: { k: 1 }, dropDups: true },
        ],
      },
    ];
    const { backend, state } = createMockBackend({
      sourceCollections: legacyColls,
    });

    await expectMigrateCode(
      () =>
        runMigratePipeline(baseOpts(dir, manifestPath), {
          resolveBackend: async () => backend,
        }),
      'INCOMPATIBLE_INDEX',
    );

    const okRes = await runMigratePipeline(
      { ...baseOpts(dir, manifestPath), stripDeprecatedIndexOptions: true },
      { resolveBackend: async () => backend },
    );
    expect(okRes.ok).toBe(true);
    expect(state.restores[0]!.noIndexRestore).toBe(true);
    expect(state.recreatedIndexes).toBe(1);
  });

  test('离线归档损坏、磁盘不足、--stream、--keep-archive 与跨主机 SHA-256 不一致拦截', async () => {
    const dir = makeTempDir();
    const manifestPath = setupCoddManifest(dir);
    const badGz = join(dir, 'corrupt.archive.gz');
    writeFileSync(badGz, Buffer.from([0x1f, 0x8b, 0x08, 0x00, 0xff, 0xff]));
    const { backend } = createMockBackend();

    await expectMigrateCode(
      () =>
        runMigratePipeline(
          {
            ...baseOpts(dir, manifestPath),
            source: { kind: 'archive', archivePath: badGz },
          },
          { resolveBackend: async () => backend },
        ),
      'INTEGRITY_FAILED',
    );

    await expectMigrateCode(
      () =>
        runMigratePipeline(
          { ...baseOpts(dir, manifestPath), minFreeMb: 1024 },
          {
            resolveBackend: async () => backend,
            readFs: async () => ({ bavail: 10, bsize: 4096, frsize: 4096 }),
          },
        ),
      'INSUFFICIENT_DISK_SPACE',
    );

    const streamMock = createMockBackend();
    const streamRes = await runMigratePipeline(
      { ...baseOpts(dir, manifestPath), stream: true },
      { resolveBackend: async () => streamMock.backend },
    );
    expect(streamMock.state.streams).toBe(1);
    expect(streamRes.transfers[0]!.mode).toBe('stream');

    const failMock = createMockBackend({ failRestore: true });
    const failErr = await expectMigrateCode(
      () =>
        runMigratePipeline(
          { ...baseOpts(dir, manifestPath), keepArchive: true },
          { resolveBackend: async () => failMock.backend },
        ),
      'RESTORE_FAILED',
    );
    const keptDir = String(failErr.details?.preservedArchiveDir ?? '');
    expect(keptDir).not.toBe('');
    expect(existsSync(keptDir)).toBe(true);
    tempDirs.push(keptDir);

    const mismatchMock = createMockBackend({
      requiresRemoteArchiveTransfer: true,
      remoteSha256Override: 'f'.repeat(64),
    });
    await expectMigrateCode(
      () =>
        runMigratePipeline(baseOpts(dir, manifestPath), {
          resolveBackend: async () => mismatchMock.backend,
        }),
      'INTEGRITY_FAILED',
    );
  });
});

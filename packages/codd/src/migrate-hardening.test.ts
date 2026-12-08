/**
 * `@iyowei/codd` 迁移加固回归单元测试:
 * - 未编码 `/` / `?` 密码与非 mongo 协议 URI 报错零密码泄露 (同时放行合法 IPv6 与查询串 `@`);
 * - 非 simple 默认 Collation 集合文本索引补齐 `collation: { locale: 'simple' }`、clustered 索引跳过、EJSON `partialFilterExpression` 透传;
 * - `isImplicitTimeseriesIndex` 精确匹配规则 (不误跳 `{ ts: 1 }` / `{ ts: 1, meta: 1 }` / 无 `metaField`);
 * - 流式管道恢复端先失败归因 (`firstFailedSide === 'restore'`) 与跨主机 SHA-256 纵深校验。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gzipSync } from 'node:zlib';

import { MigrateError, generateBundle, parseMongoUri } from './index.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { sanitizeIndexSpecForCreate } from './migrate-compat.ts';
import { spawnStreamingPipe } from './migrate-io.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
import {
  buildEndpointProbeScript,
  buildRecreateIndexesScript,
  compareDbCollections,
  isImplicitTimeseriesIndex,
  recreateSanitizedDbIndexes,
} from './migrate-probe.ts';
import type { MongoCollectionInfo } from './migrate-types.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const d = mkdtempSync(join(tmpdir(), 'codd-mig-hard-'));
  tempDirs.push(d);
  return d;
};

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 30_000);

describe('parseMongoUri 零密码泄露与合法 IPv6/查询串兼容', () => {
  test('密码含未编码 / 或 ? 以及非 mongo 协议均零明文回显', () => {
    const cases: Array<[string, 'INSECURE_URI' | 'INVALID_ARGUMENT', string]> =
      [
        [
          'mongodb://alice:SuperSecretPwd/foo@127.0.0.1:27017/huso',
          'INSECURE_URI',
          'SuperSecretPwd',
        ],
        [
          'mongodb://alice:SuperSecretPwd?foo=1@127.0.0.1:27017/huso',
          'INSECURE_URI',
          'SuperSecretPwd',
        ],
        [
          'mongodb://alice:1234/foo@127.0.0.1:27017/huso',
          'INSECURE_URI',
          '1234/foo',
        ],
        [
          'http://alice:SuperSecretPwd@127.0.0.1:27017/huso',
          'INVALID_ARGUMENT',
          'SuperSecretPwd',
        ],
      ];

    for (const [uri, expectedCode, forbidden] of cases) {
      let caught: unknown;
      try {
        parseMongoUri(uri, 'en');
      } catch (e) {
        caught = e;
      }
      expect(caught).toBeInstanceOf(MigrateError);
      expect((caught as MigrateError).code).toBe(expectedCode);
      expect((caught as MigrateError).message).not.toContain(forbidden);
    }

    for (const valid of [
      'mongodb://host:27017/db?appName=ops@team',
      'mongodb://host:27017?appName=ops@team',
      'mongodb://[::1]:27017/db?appName=ops@team',
      'mongodb://[::1]/db?appName=ops@team',
    ]) {
      const parsed = parseMongoUri(valid, 'en');
      expect(parsed.hasInlinePassword).toBe(false);
    }
  });
});

describe('复杂索引净化、Time-Series 精确识别、Clustered 与 EJSON 透传', () => {
  test('非 simple 默认 Collation 集合文本索引补齐 simple collation, clustered 索引跳过', () => {
    const textSpec = sanitizeIndexSpecForCreate(
      {
        name: 'dotted_text',
        v: 2,
        key: { tag: 1, _fts: 'text', _ftsx: 1 },
        weights: { 'meta.title': 10, 'meta.body': 2 },
        textIndexVersion: 3,
      },
      { locale: 'en', strength: 2 },
    );
    expect(textSpec).toEqual({
      key: { tag: 1, 'meta.title': 'text', 'meta.body': 'text' },
      options: {
        name: 'dotted_text',
        weights: { 'meta.title': 10, 'meta.body': 2 },
        textIndexVersion: 3,
        collation: { locale: 'simple' },
      },
    });

    const simpleCollText = sanitizeIndexSpecForCreate(
      {
        name: 'plain_text',
        v: 2,
        key: { _fts: 'text', _ftsx: 1 },
        weights: { body: 1 },
      },
      { locale: 'simple' },
    );
    expect(simpleCollText?.options.collation).toBeUndefined();

    expect(
      sanitizeIndexSpecForCreate({
        name: 'custom_cluster_id',
        v: 2,
        key: { _id: 1 },
        unique: true,
        clustered: true,
      }),
    ).toBeNull();
  });

  test('isImplicitTimeseriesIndex 仅匹配默认顺序与命名的隐式复合索引, 不误跳用户显式索引', () => {
    const tsWithMeta: MongoCollectionInfo = {
      name: 'ts_meta',
      type: 'timeseries',
      docCount: 1,
      options: { timeseries: { timeField: 'ts', metaField: 'meta' } },
      indexes: [],
    };
    expect(
      isImplicitTimeseriesIndex(tsWithMeta, {
        name: 'meta_1_ts_1',
        v: 2,
        key: { meta: 1, ts: 1 },
      }),
    ).toBe(true);
    expect(
      isImplicitTimeseriesIndex(tsWithMeta, {
        name: 'explicit_ts_only',
        v: 2,
        key: { ts: 1 },
      }),
    ).toBe(false);
    expect(
      isImplicitTimeseriesIndex(tsWithMeta, {
        name: 'explicit_ts_meta_rev',
        v: 2,
        key: { ts: 1, meta: 1 },
      }),
    ).toBe(false);
    expect(
      isImplicitTimeseriesIndex(tsWithMeta, {
        name: 'custom_name',
        v: 2,
        key: { meta: 1, ts: 1 },
      }),
    ).toBe(false);
    expect(
      isImplicitTimeseriesIndex(tsWithMeta, {
        name: 'meta_1_ts_1',
        v: 2,
        key: { meta: 1, ts: 1 },
        hidden: true,
      }),
    ).toBe(false);

    const tsNoMeta: MongoCollectionInfo = {
      name: 'ts_nometa',
      type: 'timeseries',
      docCount: 1,
      options: { timeseries: { timeField: 'ts' } },
      indexes: [],
    };
    expect(
      isImplicitTimeseriesIndex(tsNoMeta, {
        name: 'ts_1',
        v: 2,
        key: { ts: 1 },
      }),
    ).toBe(false);
  });
});

describe('Clustered 对账、EJSON 透传与净化重建', () => {
  test('compareDbCollections (--no-index-restore) 保留 clustered 索引且 EJSON 脚本支持 BSON 反序列化', async () => {
    const clusteredColl: MongoCollectionInfo = {
      name: 'clustered_c',
      type: 'collection',
      docCount: 1,
      options: {},
      indexes: [
        {
          name: 'custom_cluster_id',
          v: 2,
          key: { _id: 1 },
          unique: true,
          clustered: true,
        },
        { name: 'secondary_x', v: 2, key: { x: 1 } },
      ],
    };
    const rec = compareDbCollections({
      fromDb: 'huso',
      toDb: 'links',
      expectedCollections: [clusteredColl],
      actualCollections: [
        {
          ...clusteredColl,
          indexes: [clusteredColl.indexes[0]!],
        },
      ],
      verifiedWithUser: 'linksapp',
      verifiedWithAuthSource: 'links',
      noIndexRestore: true,
    });
    expect(rec.ok).toBe(true);

    expect(buildEndpointProbeScript(['huso'])).toContain('EJSON.serialize');
    const recreateScript = buildRecreateIndexesScript('links', [
      {
        collection: 'partial_c',
        indexes: [
          {
            key: { status: 1 },
            options: {
              name: 'partial_date',
              partialFilterExpression: {
                createdAt: { $gte: { $date: '2025-01-01T00:00:00Z' } },
              },
            },
          },
        ],
      },
    ]);
    expect(recreateScript).toContain('EJSON.deserialize');

    let capturedScript = '';
    const count = await recreateSanitizedDbIndexes({
      backend: {
        async runMongoshJson<T>(req: { script: string }): Promise<T> {
          capturedScript = req.script;
          return {
            ok: true,
            created: [
              { collection: 'ts_meta', name: 'explicit_ts_only' },
              { collection: 'coll_text', name: 'dotted_text' },
            ],
          } as T;
        },
      } as never,
      adminUri: 'mongodb://127.0.0.1:27117/?authSource=admin',
      toDb: 'links',
      sourceCollections: [
        {
          name: 'ts_meta',
          type: 'timeseries',
          docCount: 1,
          options: { timeseries: { timeField: 'ts', metaField: 'meta' } },
          indexes: [
            { name: 'meta_1_ts_1', v: 2, key: { meta: 1, ts: 1 } },
            { name: 'explicit_ts_only', v: 2, key: { ts: 1 } },
          ],
        },
        {
          name: 'coll_text',
          type: 'collection',
          docCount: 1,
          options: { collation: { locale: 'en', strength: 2 } },
          indexes: [
            { name: '_id_', v: 2, key: { _id: 1 } },
            {
              name: 'dotted_text',
              v: 2,
              key: { tag: 1, _fts: 'text', _ftsx: 1 },
              weights: { 'meta.title': 10 },
            },
          ],
        },
        clusteredColl,
      ],
      secrets: [],
    });
    expect(count).toBe(2);
    expect(capturedScript).toContain('explicit_ts_only');
    expect(capturedScript).toContain('"locale":"simple"');
    expect(capturedScript).not.toContain('custom_cluster_id');
  });
});

describe('流式管道故障归因与跨主机 SHA-256 纵深校验', () => {
  test('spawnStreamingPipe 在恢复端先失败触发 EPIPE 时准确标记 firstFailedSide=restore', async () => {
    const piped = await spawnStreamingPipe({
      dumpBin: process.execPath,
      dumpArgs: [
        '-e',
        'const chunk = Buffer.alloc(65536, 65); const t = setInterval(() => process.stdout.write(chunk), 10); t.unref?.(); setTimeout(() => process.exit(0), 5000);',
      ],
      restoreBin: process.execPath,
      restoreArgs: [
        '-e',
        'console.error("simulated --stopOnError duplicate key"); process.exit(1);',
      ],
    });
    expect(piped.restoreCode).toBe(1);
    expect(piped.firstFailedSide).toBe('restore');
    expect(piped.restoreStderr).toContain('duplicate key');
  }, 15_000);

  test('transferArchiveToRemote 返回不匹配 SHA-256 时在进入恢复前中止并清理远端', async () => {
    const dir = makeTempDir();
    const manifestPath = join(dir, 'deploy.json');
    writeFileSync(
      manifestPath,
      JSON.stringify({
        mode: 'single',
        name: 'sha',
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

    let restoreCalled = false;
    let remoteCleaned = false;
    const backend: ToolBackend = {
      info: { backend: 'remote-codd-container' },
      requiresRemoteArchiveTransfer: true,
      async runMongoshJson<T>(req: { side: 'source' | 'target' }): Promise<T> {
        return {
          version: req.side === 'source' ? '7.0.14' : '9.0.8',
          hello: {
            setName: null,
            hosts: [],
            msg: null,
            isWritablePrimary: true,
            secondary: false,
            primary: null,
          },
          databases: {
            [req.side === 'source' ? 'huso' : 'links']: {
              db: req.side === 'source' ? 'huso' : 'links',
              collections:
                req.side === 'source'
                  ? [
                      {
                        name: 'items',
                        type: 'collection',
                        docCount: 1,
                        options: {},
                        indexes: [{ name: '_id_', v: 2, key: { _id: 1 } }],
                      },
                    ]
                  : [],
              dataSizeBytes: 64,
              storageSizeBytes: 64,
            },
          },
        } as T;
      },
      async runMongodump(req) {
        writeFileSync(req.archivePath, gzipSync(Buffer.from('archive-bytes')));
        return { stderr: '' };
      },
      async transferArchiveToRemote() {
        return {
          remotePath: '/tmp/codd-mig-bad/archive.gz',
          remoteSha256: '0'.repeat(64),
          cleanupRemote: async () => {
            remoteCleaned = true;
          },
        };
      },
      async runMongorestore() {
        restoreCalled = true;
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        throw new Error('unused');
      },
    };

    let caught: unknown;
    try {
      await runMigratePipeline(
        {
          source: { kind: 'uri', uri: 'mongodb://10.0.0.5:27017/huso' },
          target: {
            kind: 'codd-manifest',
            manifestPath,
            workDir: dir,
            rootPassword: 'TestRootPassword123',
          },
          mappings: [{ fromDb: 'huso', toDb: 'links' }],
          minFreeMb: 1,
        },
        { resolveBackend: async () => backend },
      );
    } catch (e) {
      caught = e;
    }
    expect(caught).toBeInstanceOf(MigrateError);
    expect((caught as MigrateError).code).toBe('INTEGRITY_FAILED');
    expect(restoreCalled).toBe(false);
    expect(remoteCleaned).toBe(true);
  });
});

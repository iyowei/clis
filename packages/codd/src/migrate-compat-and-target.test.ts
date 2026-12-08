/**
 * `@iyowei/codd` 迁移兼容性与目标安全回归单测:
 * - 文本索引键还原 (单字段/复合/通配符)、废弃索引版本与 `collation.version` 剥离、Time-Series 隐式索引跳过;
 * - 未编码密码含 `@` 的全链路 URI 脱敏防泄露;
 * - 无隧道直连与 `remote-codd-container` 副本集从节点拒写、`directConnection=true` 贯通。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { MigrateError, generateBundle, redactMongoUris } from './index.ts';
import type { ToolBackend } from './migrate-backend-types.ts';
import { sanitizeIndexSpecForCreate } from './migrate-compat.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
import { recreateSanitizedDbIndexes } from './migrate-probe.ts';
import type { MigrateErrorCode, MongoCollectionInfo } from './migrate-types.ts';

const SOURCE_TEMPLATE_ROOT = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '../template',
);

const tempDirs: string[] = [];
const makeTempDir = (): string => {
  const d = mkdtempSync(join(tmpdir(), 'codd-mig-compat-'));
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

const sampleColl = (name: string): MongoCollectionInfo => ({
  name,
  type: 'collection',
  docCount: 2,
  options: {},
  indexes: [{ name: '_id_', v: 2, key: { _id: 1 } }],
});

describe('URI 含 @ 密码脱敏与文本/Time-Series 索引净化', () => {
  test('redactMongoUris 对未编码含 @ 密码贪婪打码且不误伤查询串中的 @', () => {
    expect(redactMongoUris('mongodb://alice:p@ss@host:27017/db')).toBe(
      'mongodb://[**REDACTED**]@host:27017/db',
    );
    expect(
      redactMongoUris(
        'mongodb://alice:a@b@c@10.0.0.1:27017,10.0.0.2:27017/app?authSource=admin',
      ),
    ).toBe(
      'mongodb://[**REDACTED**]@10.0.0.1:27017,10.0.0.2:27017/app?authSource=admin',
    );
    expect(
      redactMongoUris(
        'mongodb+srv://alice:p@ss@cluster.example.net/db?retryWrites=true',
      ),
    ).toBe(
      'mongodb+srv://[**REDACTED**]@cluster.example.net/db?retryWrites=true',
    );
    expect(
      redactMongoUris('mongodb://alice:p@ss@host:27017?authSource=admin'),
    ).toBe('mongodb://[**REDACTED**]@host:27017?authSource=admin');
    expect(
      redactMongoUris(
        'src=mongodb://u1:p@1@h1:27017/a dst=mongodb://u2:p@2@h2:27017/b',
      ),
    ).toBe(
      'src=mongodb://[**REDACTED**]@h1:27017/a dst=mongodb://[**REDACTED**]@h2:27017/b',
    );
    expect(redactMongoUris('mongodb://host:27017/db?appName=ops@team')).toBe(
      'mongodb://host:27017/db?appName=ops@team',
    );
    expect(redactMongoUris('mongodb://host:27017?appName=ops@team')).toBe(
      'mongodb://host:27017?appName=ops@team',
    );
  });

  test('sanitizeIndexSpecForCreate 还原单字段/复合/通配符文本索引键并剥离废弃低版本与 collation.version', () => {
    const singleText = sanitizeIndexSpecForCreate({
      name: 'body_text',
      v: 2,
      key: { _fts: 'text', _ftsx: 1 },
      weights: { body: 1 },
      default_language: 'english',
      language_override: 'language',
      textIndexVersion: 3,
    });
    expect(singleText).toEqual({
      key: { body: 'text' },
      options: {
        name: 'body_text',
        weights: { body: 1 },
        default_language: 'english',
        language_override: 'language',
        textIndexVersion: 3,
      },
    });

    const compoundText = sanitizeIndexSpecForCreate({
      name: 'tenant_text_created',
      v: 1,
      key: { tenantId: 1, _fts: 'text', _ftsx: 1, createdAt: -1 },
      weights: { title: 10, body: 2 },
      default_language: 'none',
      language_override: 'lang',
      textIndexVersion: 2,
      background: true,
      dropDups: true,
    });
    expect(compoundText).not.toBeNull();
    expect(Object.keys(compoundText!.key)).toEqual([
      'tenantId',
      'title',
      'body',
      'createdAt',
    ]);
    expect(compoundText).toEqual({
      key: { tenantId: 1, title: 'text', body: 'text', createdAt: -1 },
      options: {
        name: 'tenant_text_created',
        weights: { title: 10, body: 2 },
        default_language: 'none',
        language_override: 'lang',
      },
    });

    const wildcardText = sanitizeIndexSpecForCreate({
      name: '$**_text',
      v: 2,
      key: { _fts: 'text', _ftsx: 1 },
      weights: { '$**': 1 },
      textIndexVersion: 3,
    });
    expect(wildcardText?.key).toEqual({ '$**': 'text' });

    expect(
      sanitizeIndexSpecForCreate({
        name: 'broken_text',
        v: 2,
        key: { _fts: 'text', _ftsx: 1 },
      }),
    ).toBeNull();

    const oldGeo = sanitizeIndexSpecForCreate({
      name: 'geo_old',
      v: 1,
      key: { loc: '2dsphere' },
      '2dsphereIndexVersion': 2,
      collation: { locale: 'en', strength: 2, version: '57.1' },
    });
    expect(oldGeo).toEqual({
      key: { loc: '2dsphere' },
      options: {
        name: 'geo_old',
        collation: { locale: 'en', strength: 2 },
      },
    });

    const modernGeo = sanitizeIndexSpecForCreate({
      name: 'geo_v3',
      v: 2,
      key: { loc: '2dsphere' },
      '2dsphereIndexVersion': 3,
    });
    expect(modernGeo?.options['2dsphereIndexVersion']).toBe(3);
  });

  test('recreateSanitizedDbIndexes 跳过 Time-Series 隐式默认索引并正确还原文本索引', async () => {
    let capturedScript = '';
    const mockBackend = {
      async runMongoshJson<T>(req: { script: string }): Promise<T> {
        capturedScript = req.script;
        return {
          ok: true,
          created: [
            { collection: 'metrics_ts', name: 'meta_1_val_1' },
            { collection: 'user notes', name: 'body_text' },
          ],
        } as T;
      },
    } as never;

    const count = await recreateSanitizedDbIndexes({
      backend: mockBackend,
      adminUri: 'mongodb://127.0.0.1:27117/?authSource=admin',
      toDb: 'links',
      sourceCollections: [
        {
          name: 'metrics_ts',
          type: 'timeseries',
          docCount: 1,
          options: { timeseries: { timeField: 'ts', metaField: 'meta' } },
          indexes: [
            { name: 'meta_1_ts_1', v: 2, key: { meta: 1, ts: 1 } },
            { name: 'meta_1_val_1', v: 2, key: { meta: 1, val: 1 } },
          ],
        },
        {
          name: 'user notes',
          type: 'collection',
          docCount: 2,
          options: {},
          indexes: [
            { name: '_id_', v: 2, key: { _id: 1 } },
            {
              name: 'body_text',
              v: 2,
              key: { _fts: 'text', _ftsx: 1 },
              weights: { body: 1 },
              textIndexVersion: 3,
            },
          ],
        },
      ],
      secrets: [],
    });

    expect(count).toBe(2);
    expect(capturedScript).not.toContain('meta_1_ts_1');
    expect(capturedScript).toContain('meta_1_val_1');
    expect(capturedScript).not.toContain('"_fts"');
    expect(capturedScript).toContain('"body":"text"');
  });
});

describe('无隧道副本集从节点拒写与 remote-codd-container directConnection', () => {
  const setupRsManifest = (dir: string): string => {
    const rsManifest = join(dir, 'deploy-rs.json');
    writeFileSync(
      rsManifest,
      JSON.stringify({
        mode: 'replica-set',
        name: 'rsprod',
        port: 27117,
        hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32 },
        apps: [{ db: 'links', user: 'linksapp' }],
        nodes: [
          {
            os: 'linux',
            name: 'node1',
            host: 'rs-node1.internal',
            bindIp: '10.0.0.11',
            sshTarget: 'ops@10.0.0.11',
            backupDir: '/var/backups/mongo',
          },
          {
            os: 'linux',
            name: 'node2',
            host: 'rs-node2.internal',
            bindIp: '10.0.0.12',
            sshTarget: 'ops@10.0.0.12',
            backupDir: '/var/backups/mongo',
          },
          {
            os: 'linux',
            name: 'node3',
            host: 'rs-node3.internal',
            bindIp: '10.0.0.13',
            sshTarget: 'ops@10.0.0.13',
            backupDir: '/var/backups/mongo',
          },
        ],
      }),
    );
    generateBundle({
      workDir: dir,
      globalStateDir: join(dir, 'state'),
      manifestPath: 'deploy-rs.json',
      templateDir: SOURCE_TEMPLATE_ROOT,
    });
    return rsManifest;
  };

  test('无隧道直连与 remote-codd-container 命中副本集从节点均拦截, 且 remote-codd-container 对 replica-set 全链路补齐 directConnection=true', async () => {
    const dir = makeTempDir();
    const rsManifest = setupRsManifest(dir);
    let targetWritable = false;
    const seenTargetUris: string[] = [];

    const backend: ToolBackend = {
      info: { backend: 'remote-codd-container', toolsImage: 'mongo-tools:9.0' },
      requiresRemoteArchiveTransfer: true,
      async runMongoshJson<T>(req: {
        uri: string;
        script: string;
        side: 'source' | 'target';
      }): Promise<T> {
        if (req.side === 'target') seenTargetUris.push(req.uri);
        if (!req.script.includes('buildInfo')) {
          return { db: 'links', collections: [sampleColl('users')] } as T;
        }
        if (req.side === 'source') {
          return {
            version: '7.0.14',
            hello: {
              setName: null,
              hosts: [],
              msg: null,
              isWritablePrimary: true,
              secondary: false,
              primary: null,
            },
            databases: {
              huso: {
                db: 'huso',
                collections: [sampleColl('users')],
                dataSizeBytes: 100,
                storageSizeBytes: 100,
              },
            },
          } as T;
        }
        return {
          version: '9.0.8',
          hello: {
            setName: 'rs0',
            hosts: ['10.0.0.11:27117', '10.0.0.12:27117', '10.0.0.13:27117'],
            msg: null,
            isWritablePrimary: targetWritable,
            secondary: !targetWritable,
            primary: '10.0.0.12:27117',
          },
          databases: {
            links: {
              db: 'links',
              collections: [],
              dataSizeBytes: 0,
              storageSizeBytes: 0,
            },
          },
        } as T;
      },
      async runMongodump() {
        throw new Error('unused');
      },
      async runMongodumpRemote() {
        return {
          remotePath: '/tmp/codd-mig-rs/dump.archive.gz',
          sizeBytes: 512,
          sha256: 'c'.repeat(64),
          stderr: '',
          cleanupRemote: async () => undefined,
        };
      },
      async runMongorestore(req) {
        seenTargetUris.push(req.uri);
        return { stderr: '' };
      },
      async runStreamDumpRestore() {
        throw new Error('unused');
      },
    };

    const directSecErr = await expectCode(
      () =>
        runMigratePipeline(
          {
            source: { kind: 'uri', uri: 'mongodb://10.0.0.5:27017/huso' },
            target: {
              kind: 'uri',
              uri: 'mongodb://10.0.0.11:27117/links?directConnection=true',
            },
            mappings: [{ fromDb: 'huso', toDb: 'links' }],
            minFreeMb: 1,
            locale: 'en',
          },
          { resolveBackend: async () => backend },
        ),
      'MIGRATE_ERROR',
    );
    expect(directSecErr.message).toContain('PRIMARY');
    expect(directSecErr.message).toContain('10.0.0.12:27117');

    seenTargetUris.length = 0;
    await expectCode(
      () =>
        runMigratePipeline(
          {
            source: { kind: 'uri', uri: 'mongodb://10.0.0.5:27017/huso' },
            target: {
              kind: 'codd-manifest',
              manifestPath: rsManifest,
              workDir: dir,
              rootPassword: 'TestRootPassword123',
              appPasswords: { links: 'TestLinksPassword123' },
            },
            mappings: [{ fromDb: 'huso', toDb: 'links' }],
            minFreeMb: 1,
            locale: 'en',
          },
          { resolveBackend: async () => backend },
        ),
      'MIGRATE_ERROR',
    );
    expect(seenTargetUris[0]).toContain('directConnection=true');

    targetWritable = true;
    seenTargetUris.length = 0;
    const okRes = await runMigratePipeline(
      {
        source: { kind: 'uri', uri: 'mongodb://10.0.0.5:27017/huso' },
        target: {
          kind: 'codd-manifest',
          manifestPath: rsManifest,
          workDir: dir,
          rootPassword: 'TestRootPassword123',
          appPasswords: { links: 'TestLinksPassword123' },
        },
        mappings: [{ fromDb: 'huso', toDb: 'links' }],
        minFreeMb: 1,
        locale: 'en',
      },
      { resolveBackend: async () => backend },
    );
    expect(okRes.ok).toBe(true);
    expect(seenTargetUris.length).toBeGreaterThanOrEqual(3);
    for (const u of seenTargetUris) {
      expect(u).toContain('directConnection=true');
    }
  });
});

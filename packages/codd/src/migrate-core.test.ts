/**
 * `@iyowei/codd` 迁移核心原语单元测试:
 * 覆盖 URI 解析/编码/脱敏、防注入与私有协议拦截、带空格/特殊字符集合命名空间映射、
 * 系统库拦截、跨版本 `< 4.4` 与不兼容索引拦截、`mongorestore` 跨版本 Warning 放行。
 */
import { describe, expect, test } from 'bun:test';

import {
  MigrateError,
  analyzeCrossVersionRisks,
  assertSupportedSourceVersion,
  buildMongoConnectionUri,
  buildMongorestoreNsArgs,
  escapeNsPattern,
  extractCrossVersionWarnings,
  isCrossVersionRestoreWarning,
  parseDbMappings,
  parseMongoUri,
  parseMongoVersion,
  redactMongoUris,
  validateDbNameForMigrate,
} from './index.ts';
import {
  classifyWireProtocolError,
  sanitizeIndexSpecForCreate,
} from './migrate-compat.ts';
import { rewriteLoopbackForContainer } from './migrate-local-container.ts';
import { filterDbCollections } from './migrate-namespace.ts';
import { compareDbCollections } from './migrate-probe.ts';
import { formatToolConfigYaml, rewriteMongoUriHosts } from './migrate-uri.ts';

describe('URI 解析、URL 编码、防注入与日志脱敏', () => {
  test('严格拒绝私有容器协议 URI (docker:// / podman:// / ssh+mongodb:// / k8s://)', () => {
    for (const bad of [
      'docker://mongo-container/huso',
      'podman://mongo/huso',
      'ssh+mongodb://ops@host/huso',
      'k8s://data/mongo/huso',
      'http://127.0.0.1:27017/huso',
    ]) {
      expect(() => parseMongoUri(bad)).toThrow(MigrateError);
    }
    expect(() => parseMongoUri('mongodb://host:27017/db\ninjected')).toThrow(
      MigrateError,
    );
    expect(() =>
      parseMongoUri('mongodb+srv://cluster.example.com:27017/db'),
    ).toThrow(MigrateError);
  });

  test('用户名/密码含 @ : / ? # % 时严格 encodeURIComponent, 隧道模式补齐 directConnection=true 且不锁死 SCRAM-SHA-256', () => {
    const parsed = parseMongoUri(
      'mongodb://mongo-node1:27017,mongo-node2:27017/huso?replicaSet=rs0',
    );
    expect(parsed.hasInlinePassword).toBe(false);
    expect(parsed.defaultDb).toBe('huso');

    const built = buildMongoConnectionUri({
      parsed,
      username: 'ops@team:1',
      password: 'p@ss:w/r?d#1%2',
      authSource: 'admin',
      overrideHostPort: { host: '127.0.0.1', port: 45123 },
      forceDirectConnection: true,
    });
    expect(built).toContain(
      'ops%40team%3A1:p%40ss%3Aw%2Fr%3Fd%231%252@127.0.0.1:45123/huso',
    );
    expect(built).toContain('directConnection=true');
    expect(built).not.toContain('replicaSet=');
    expect(built).not.toContain('authMechanism=SCRAM-SHA-256');

    const yaml = formatToolConfigYaml(built);
    expect(yaml.startsWith('uri: "mongodb://')).toBe(true);
    expect(yaml.endsWith('"\n')).toBe(true);
  });

  test('redactMongoUris 强制打码 URI 凭据段与明文/编码密码', () => {
    const secret = 's3cr@t:pass#99';
    const raw = `connect failed mongodb://admin:${encodeURIComponent(secret)}@10.0.0.1:27017/app?authSource=admin detail=${secret}`;
    const redacted = redactMongoUris(raw, [secret]);
    expect(redacted).toContain('mongodb://[**REDACTED**]@10.0.0.1:27017/app');
    expect(redacted).not.toContain(secret);
    expect(redacted).not.toContain(encodeURIComponent(secret));

    const parsedInline = parseMongoUri(
      'mongodb://alice:topsecret@127.0.0.1:27017/db',
    );
    expect(parsedInline.hasInlinePassword).toBe(true);
    expect(parsedInline.redacted).toBe(
      'mongodb://[**REDACTED**]@127.0.0.1:27017/db',
    );
  });

  test('rewriteMongoUriHosts 与容器回环重写绝不误改用户名 localhost 且完整处理多主机与 [::1]', () => {
    const withLocalhostUser =
      'mongodb://localhost:secret@prod-db.internal:27017/huso?authSource=admin';
    expect(
      rewriteLoopbackForContainer(withLocalhostUser, 'podman', 'darwin'),
    ).toBe(withLocalhostUser);

    const multiLoopback =
      'mongodb://alice:pwd@127.0.0.1:27017,localhost:27018,[::1]:27019/huso';
    expect(rewriteLoopbackForContainer(multiLoopback, 'podman', 'darwin')).toBe(
      'mongodb://alice:pwd@host.containers.internal:27017,host.containers.internal:27018,host.containers.internal:27019/huso',
    );

    const remapped = rewriteMongoUriHosts(
      'mongodb://localhost:pwd@10.0.0.5:27117/admin?authSource=admin',
      () => ({ host: 'mongo-abcd1234', port: 27117 }),
    );
    expect(remapped).toBe(
      'mongodb://localhost:pwd@mongo-abcd1234:27117/admin?authSource=admin',
    );
  });
});

describe('系统库拦截与带空格/特殊字符集合命名空间映射', () => {
  test('源或目标指向 admin / local / config (含大小写变体) 均硬拦截', () => {
    for (const sysDb of ['admin', 'local', 'config', 'ADMIN', 'Config']) {
      expect(() => validateDbNameForMigrate(sysDb, 'source')).toThrow(
        MigrateError,
      );
      expect(() => validateDbNameForMigrate(sysDb, 'target')).toThrow(
        MigrateError,
      );
      expect(() => parseDbMappings({ fromDb: sysDb, toDb: 'app' })).toThrow(
        MigrateError,
      );
      expect(() => parseDbMappings({ fromDb: 'app', toDb: sysDb })).toThrow(
        MigrateError,
      );
      expect(() => parseDbMappings({ maps: [`${sysDb}=app`] })).toThrow(
        MigrateError,
      );
      expect(() => parseDbMappings({ maps: [`app=${sysDb}`] })).toThrow(
        MigrateError,
      );
    }
  });

  test('支持单库改名与多库 --map, 拦截冲突与重复目标库', () => {
    expect(parseDbMappings({ fromDb: 'huso', toDb: 'links' })).toEqual([
      { fromDb: 'huso', toDb: 'links' },
    ]);
    expect(parseDbMappings({ maps: ['huso=links', 'blog=cms'] })).toEqual([
      { fromDb: 'huso', toDb: 'links' },
      { fromDb: 'blog', toDb: 'cms' },
    ]);
    expect(() => parseDbMappings({ fromDb: 'a', maps: ['a=b'] })).toThrow(
      MigrateError,
    );
    expect(() => parseDbMappings({ maps: ['a=same', 'b=same'] })).toThrow(
      MigrateError,
    );
  });

  test('带空格与特殊字符集合名不按空白分词, 精确转义 * / $ / \\ 并兼容 GridFS fs.files', () => {
    expect(escapeNsPattern('invite codes')).toBe('invite codes');
    expect(escapeNsPattern('price$usd*2026\\v1')).toBe(
      'price\\$usd\\*2026\\\\v1',
    );

    const colls = [
      {
        name: 'invite codes',
        type: 'collection' as const,
        docCount: 5,
        indexes: [],
        options: {},
      },
      {
        name: 'deleted items',
        type: 'collection' as const,
        docCount: 2,
        indexes: [],
        options: {},
      },
      {
        name: 'user settings',
        type: 'collection' as const,
        docCount: 1,
        indexes: [],
        options: {},
      },
      {
        name: 'price$usd*1',
        type: 'collection' as const,
        docCount: 3,
        indexes: [],
        options: {},
      },
      {
        name: 'fs.files',
        type: 'collection' as const,
        docCount: 4,
        indexes: [],
        options: {},
      },
    ];
    const known = new Set(['huso']);
    const filtered = filterDbCollections({
      fromDb: 'huso',
      collections: colls,
      knownSrcDbs: known,
      includePatterns: ['invite codes', 'price$usd*1', 'fs.files'],
      excludePatterns: ['deleted items'],
    });
    expect(filtered.map((c) => c.name)).toEqual([
      'invite codes',
      'price$usd*1',
      'fs.files',
    ]);

    const nsArgs = buildMongorestoreNsArgs({
      mapping: { fromDb: 'huso', toDb: 'links' },
      knownSrcDbs: known,
      discoveredCollections: filtered,
      includePatterns: ['invite codes', 'price$usd*1', 'fs.files'],
    });
    expect(nsArgs).toContain('--nsInclude=huso.invite codes');
    expect(nsArgs).toContain('--nsFrom=huso.invite codes');
    expect(nsArgs).toContain('--nsTo=links.invite codes');
    expect(nsArgs).toContain('--nsInclude=huso.price\\$usd\\*1');
    expect(nsArgs).toContain('--nsFrom=huso.price\\$usd\\*1');
    expect(nsArgs).toContain('--nsTo=links.price\\$usd\\*1');
    expect(nsArgs).toContain('--nsInclude=huso.fs.files');
  });

  test('多库 --include 仅命中单库时, 其它库返回空集合与空 nsArgs (绝不误迁整库); 过滤视图不附带 system.views', () => {
    const known = new Set(['dbA', 'dbB']);
    const dbBColls = [
      {
        name: 'orders',
        type: 'collection' as const,
        docCount: 10,
        indexes: [],
        options: {},
      },
    ];
    expect(
      filterDbCollections({
        fromDb: 'dbB',
        collections: dbBColls,
        knownSrcDbs: known,
        includePatterns: ['dbA.users'],
      }),
    ).toEqual([]);
    expect(
      buildMongorestoreNsArgs({
        mapping: { fromDb: 'dbB', toDb: 'dstB' },
        knownSrcDbs: known,
        discoveredCollections: [],
        includePatterns: ['dbA.users'],
      }),
    ).toEqual([]);

    const viewArgs = buildMongorestoreNsArgs({
      mapping: { fromDb: 'dbA', toDb: 'dstA' },
      knownSrcDbs: known,
      discoveredCollections: [
        {
          name: 'active_view',
          type: 'view',
          docCount: null,
          indexes: [],
          options: { viewOn: 'users' },
        },
      ],
      includePatterns: ['active_view'],
    });
    expect(viewArgs).toContain('--nsInclude=dbA.active_view');
    expect(viewArgs.some((a) => a.includes('system.views'))).toBe(false);
  });
});

describe('跨版本兼容性、不兼容索引拦截与 mongorestore Warning 放行', () => {
  test('源库 < 4.4 与 OP_QUERY 线协议错误均拦截并引导 --from-archive 离线迁移', () => {
    const v42 = parseMongoVersion('4.2.24')!;
    const v44 = parseMongoVersion('4.4.29')!;
    expect(() => assertSupportedSourceVersion(v42, 'zh')).toThrow(
      '--from-archive',
    );
    expect(() => assertSupportedSourceVersion(v42, 'en')).toThrow(
      '--from-archive',
    );
    expect(() => assertSupportedSourceVersion(v44, 'en')).not.toThrow();

    const wireErr = classifyWireProtocolError(
      'MongoServerError: Unsupported OP_QUERY command: ismaster',
      'zh',
    );
    expect(wireErr).toBeInstanceOf(MigrateError);
    expect(wireErr?.code).toBe('UNSUPPORTED_SOURCE_VERSION');
    expect(wireErr?.message).toContain('--from-archive');
  });

  test('Preflight 拦截 v:1 / geoHaystack / dropDups 索引并标出 2dsphere / Validator / Views / Time-Series / Capped / Collation', () => {
    const v44 = parseMongoVersion('4.4.29')!;
    const v90 = parseMongoVersion('9.0.8')!;
    const colls = {
      huso: [
        {
          name: 'legacy items',
          type: 'collection' as const,
          docCount: 10,
          options: {
            capped: true,
            validator: { $jsonSchema: { bsonType: 'object' } },
            collation: { locale: 'en', strength: 2 },
          },
          indexes: [
            { name: '_id_', v: 2, key: { _id: 1 } },
            {
              name: 'old_v1',
              v: 1,
              key: { code: 1 },
              dropDups: true,
              background: true,
            },
            {
              name: 'geo_hay',
              v: 2,
              key: { loc: 'geoHaystack', type: 1 },
              bucketSize: 5,
            },
            { name: 'geo_2ds', v: 2, key: { point: '2dsphere' } },
          ],
        },
        {
          name: 'active_view',
          type: 'view' as const,
          docCount: null,
          options: { viewOn: 'legacy items' },
          indexes: [],
        },
        {
          name: 'metrics_ts',
          type: 'timeseries' as const,
          docCount: 100,
          options: { timeseries: { timeField: 'ts' } },
          indexes: [],
        },
      ],
    };

    const strictRisks = analyzeCrossVersionRisks({
      sourceVersion: v44,
      targetVersion: v90,
      collectionsByDb: colls,
      renamedDbs: new Set(['huso']),
      stripDeprecatedIndexOptions: false,
      noIndexRestore: false,
    });
    const codes = new Set(strictRisks.map((r) => r.code));
    expect(codes.has('INDEX_V1_LEGACY')).toBe(true);
    expect(codes.has('INDEX_GEOHAYSTACK_REMOVED')).toBe(true);
    expect(codes.has('INDEX_DEPRECATED_OPTIONS')).toBe(true);
    expect(codes.has('INDEX_2DSPHERE_STRICT_GEOJSON')).toBe(true);
    expect(codes.has('COLLECTION_VALIDATOR')).toBe(true);
    expect(codes.has('COLLECTION_VIEW')).toBe(true);
    expect(codes.has('COLLECTION_TIMESERIES')).toBe(true);
    expect(codes.has('COLLECTION_CAPPED')).toBe(true);
    expect(codes.has('COLLECTION_COLLATION')).toBe(true);
    expect(
      strictRisks.filter((r) => r.severity === 'block').length,
    ).toBeGreaterThanOrEqual(3);

    // 传入 --strip-deprecated-index-options 后 v:1 与 dropDups 降为 warn, geoHaystack 仍被拦截
    const strippedRisks = analyzeCrossVersionRisks({
      sourceVersion: v44,
      targetVersion: v90,
      collectionsByDb: colls,
      renamedDbs: new Set(['huso']),
      stripDeprecatedIndexOptions: true,
      noIndexRestore: false,
    });
    expect(
      strippedRisks.filter((r) => r.severity === 'block').map((r) => r.code),
    ).toEqual(['INDEX_GEOHAYSTACK_REMOVED']);

    // sanitizeIndexSpecForCreate 剥离废弃字段并保留合法选项
    const cleaned = sanitizeIndexSpecForCreate({
      name: 'old_v1',
      v: 1,
      key: { code: 1 },
      unique: true,
      dropDups: true,
      background: true,
      ns: 'huso.legacy items',
    });
    expect(cleaned).toEqual({
      key: { code: 1 },
      options: { name: 'old_v1', unique: true },
    });
  });

  test('正确识别并放行 mongorestore 跨版本预期 Warning', () => {
    const stderr = [
      '2026-12-08T10:00:00.000+0800\tWARNING: Cross-version dump & restore is unsupported',
      '2026-12-08T10:00:01.000+0800\t42 document(s) restored successfully. 0 document(s) failed to restore.',
    ].join('\n');
    expect(
      isCrossVersionRestoreWarning(
        'WARNING: Cross-version dump & restore is unsupported',
      ),
    ).toBe(true);
    expect(extractCrossVersionWarnings(stderr)).toHaveLength(1);
  });

  test('v: 0 远古索引被拦截, 且 Time-Series 集合在 --no-index-restore 下对账放行隐式默认索引', () => {
    const v44 = parseMongoVersion('4.4.29')!;
    const v90 = parseMongoVersion('9.0.8')!;
    const v0Risks = analyzeCrossVersionRisks({
      sourceVersion: v44,
      targetVersion: v90,
      collectionsByDb: {
        huso: [
          {
            name: 'ancient',
            type: 'collection',
            docCount: 1,
            options: {},
            indexes: [
              { name: '_id_', v: 2, key: { _id: 1 } },
              { name: 'very_old', v: 0, key: { a: 1 } },
            ],
          },
        ],
      },
      renamedDbs: new Set(),
      stripDeprecatedIndexOptions: false,
      noIndexRestore: false,
    });
    expect(
      v0Risks.some(
        (r) => r.code === 'INDEX_V1_LEGACY' && r.severity === 'block',
      ),
    ).toBe(true);

    const tsColl = {
      name: 'metrics_ts',
      type: 'timeseries' as const,
      docCount: 5,
      options: { timeseries: { timeField: 'ts', metaField: 'meta' } },
      indexes: [
        { name: 'meta_1_ts_1', v: 2, key: { meta: 1, ts: 1 } },
        { name: 'extra_secondary', v: 2, key: { v: 1 } },
      ],
    };
    const rec = compareDbCollections({
      fromDb: 'huso',
      toDb: 'links',
      expectedCollections: [tsColl],
      actualCollections: [
        {
          ...tsColl,
          indexes: [{ name: 'meta_1_ts_1', v: 2, key: { meta: 1, ts: 1 } }],
        },
      ],
      verifiedWithUser: 'linksapp',
      verifiedWithAuthSource: 'links',
      noIndexRestore: true,
    });
    expect(rec.ok).toBe(true);
    expect(rec.collections[0]!.indexesMatched).toBe(true);
  });
});

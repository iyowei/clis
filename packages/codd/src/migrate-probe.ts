/**
 * `mongosh` 只读 Preflight 体检、后置业务账号验真对账与净化索引重建脚本构造器。
 * 安全约束:
 * - 连接串一律经 `process.env.CODD_MONGO_URI` 注入, 严禁写入脚本正文或 `argv`;
 * - 访问集合一律使用 `db.getCollection(name)` (绝不使用 `db[name]`), 完整兼容含空格、点号与 JS 保留字集合名;
 * - 源端仅执行纯只读命令 (`buildInfo` / `hello` / `isMaster` / `dbStats` / `listCollections` / `countDocuments` / `getIndexes`)。
 */
import { type CoddLocale, loc } from './locale.ts';
import {
  classifyWireProtocolError,
  parseMongoVersion,
  sanitizeIndexSpecForCreate,
} from './migrate-compat.ts';
import type { ToolBackend } from './migrate-tools.ts';
import {
  type CollectionReconcileEntry,
  type DbReconcileReport,
  MigrateError,
  type MongoCollectionInfo,
  type MongoDbInspectInfo,
  type MongoEndpointProbe,
  type MongoIndexInfo,
  type MongoTopologyKind,
} from './migrate-types.ts';

const buildCollectCollectionsJs = (includeOptions: boolean): string => `
  const rawColls = d.getCollectionInfos({}, { nameOnly: false, authorizedCollections: true }) || [];
  const collections = [];
  for (const info of rawColls) {
    const cname = info.name;
    if (!cname || cname.startsWith('system.')) continue;
    let ctype = 'collection';
    if (info.type === 'view') ctype = 'view';
    else if (info.type === 'timeseries' || (info.options && info.options.timeseries)) ctype = 'timeseries';
    let docCount = null;
    let indexes = [];
    if (ctype !== 'view') {
      const coll = d.getCollection(cname);
      docCount = coll.countDocuments({});
      const rawIndexes = coll.getIndexes() || [];
      indexes = typeof EJSON !== 'undefined' && typeof EJSON.serialize === 'function'
        ? EJSON.serialize(rawIndexes, { relaxed: true })
        : rawIndexes;
    }
    collections.push({
      name: cname,
      type: ctype,
      docCount: docCount,
      indexes: indexes,
      options: ${
        includeOptions
          ? `{
        ...(info.options && info.options.capped ? { capped: true } : {}),
        ...(info.options && info.options.validator ? { validator: info.options.validator } : {}),
        ...(info.options && info.options.timeseries ? { timeseries: info.options.timeseries } : {}),
        ...(info.options && info.options.collation ? { collation: info.options.collation } : {}),
        ...(info.options && info.options.viewOn ? { viewOn: info.options.viewOn } : {}),
      }`
          : '{}'
      },
    });
  }`;

/** 构造在 `mongosh` 中运行的纯只读探测脚本 (通过 `JSON.stringify` 注入库名数组, 零拼接) */
export const buildEndpointProbeScript = (
  dbNames: readonly string[],
): string => {
  const dbsJson = JSON.stringify([...dbNames]);
  return `
const uri = process.env.CODD_MONGO_URI;
const conn = new Mongo(uri);
const adminDb = conn.getDB('admin');
const buildInfo = adminDb.runCommand({ buildInfo: 1 });
let adminStats = {};
try { adminStats = adminDb.runCommand({ dbStats: 1 }); } catch (_e) { adminStats = {}; }
let helloRes = {};
try { helloRes = adminDb.runCommand({ hello: 1 }); } catch (_e) { helloRes = adminDb.runCommand({ isMaster: 1 }); }
let listDbs = null;
try {
  const ld = adminDb.runCommand({ listDatabases: 1, nameOnly: true });
  if (ld && Array.isArray(ld.databases)) listDbs = ld.databases.map((x) => String(x.name || '')).filter(Boolean);
} catch (_e) { listDbs = null; }
const targetDbs = ${dbsJson};
const databases = {};
for (const dbName of targetDbs) {
  const d = conn.getDB(dbName);
  let stats = {};
  try { stats = d.runCommand({ dbStats: 1 }); } catch (_e) { stats = {}; }
${buildCollectCollectionsJs(true)}
  const fsTotal = Number(stats.fsTotalSize || adminStats.fsTotalSize || 0);
  const fsUsed = Number(stats.fsTotalSize ? (stats.fsUsedSize || 0) : (adminStats.fsUsedSize || 0));
  databases[dbName] = {
    db: dbName,
    collections: collections,
    dataSizeBytes: Number(stats.dataSize || 0),
    storageSizeBytes: Number(stats.storageSize || 0),
    ...(fsTotal > 0 ? { fsTotalSizeBytes: fsTotal, fsUsedSizeBytes: fsUsed } : {}),
  };
}
print('__CODD_MIGRATE_JSON__:' + JSON.stringify({
  version: String(buildInfo.version || ''),
  hello: {
    setName: helloRes.setName || null,
    hosts: Array.isArray(helloRes.hosts) ? helloRes.hosts : [],
    msg: helloRes.msg || null,
    isWritablePrimary: Boolean(helloRes.isWritablePrimary || helloRes.ismaster),
    secondary: Boolean(helloRes.secondary),
    primary: helloRes.primary || null,
  },
  allDatabaseNames: listDbs,
  databases: databases,
}));
`.trim();
};

/** 构造以目标业务账号连接的单库验真脚本 (只访问目标库, 不要求 admin 权限!) */
export const buildAppAccountVerifyScript = (dbName: string): string => {
  const dbJson = JSON.stringify(dbName);
  return `
const uri = process.env.CODD_MONGO_URI;
const conn = new Mongo(uri);
const d = conn.getDB(${dbJson});
${buildCollectCollectionsJs(false)}
print('__CODD_MIGRATE_JSON__:' + JSON.stringify({ db: ${dbJson}, collections: collections }));
`.trim();
};

/** 构造 `--strip-deprecated-index-options` 下的净化索引重建脚本 */
export const buildRecreateIndexesScript = (
  dbName: string,
  specsByCollection: ReadonlyArray<{
    collection: string;
    indexes: ReadonlyArray<{
      key: Record<string, unknown>;
      options: Record<string, unknown>;
    }>;
  }>,
): string => {
  const payload = JSON.stringify({ dbName, specsByCollection });
  return `
const uri = process.env.CODD_MONGO_URI;
const conn = new Mongo(uri);
const cfg = ${payload};
const d = conn.getDB(cfg.dbName);
const created = [];
for (const item of cfg.specsByCollection) {
  const coll = d.getCollection(item.collection);
  for (const spec of item.indexes) {
    const keyObj = typeof EJSON !== 'undefined' && typeof EJSON.deserialize === 'function'
      ? EJSON.deserialize(spec.key)
      : spec.key;
    const optsObj = typeof EJSON !== 'undefined' && typeof EJSON.deserialize === 'function'
      ? EJSON.deserialize(spec.options)
      : spec.options;
    const name = coll.createIndex(keyObj, optsObj);
    created.push({ collection: item.collection, name: name });
  }
}
print('__CODD_MIGRATE_JSON__:' + JSON.stringify({ ok: true, created: created }));
`.trim();
};

interface RawProbePayload {
  version: string;
  hello: {
    setName: string | null;
    hosts: string[];
    msg: string | null;
    isWritablePrimary: boolean;
    secondary: boolean;
    primary: string | null;
  };
  allDatabaseNames?: string[] | null;
  databases: Record<string, MongoDbInspectInfo>;
}

const inferTopology = (hello: RawProbePayload['hello']): MongoTopologyKind => {
  if (hello.msg === 'isdbgrid') return 'sharded';
  if (hello.setName) return 'replica-set';
  return 'standalone';
};

/** 对源或目标 MongoDB 执行只读 Preflight 探测 */
export const probeMongoEndpoint = async (opts: {
  backend: ToolBackend;
  uri: string;
  dbNames: readonly string[];
  secrets: readonly string[];
  side: 'source' | 'target';
  locale?: CoddLocale;
}): Promise<MongoEndpointProbe> => {
  const { backend, uri, dbNames, secrets, side, locale } = opts;
  try {
    const raw = await backend.runMongoshJson<RawProbePayload>({
      uri,
      script: buildEndpointProbeScript(dbNames),
      secrets,
      side,
    });
    const parsedVer = parseMongoVersion(raw.version);
    if (!parsedVer) {
      throw new MigrateError(
        'MIGRATE_ERROR',
        loc(
          locale,
          `无法解析 MongoDB 版本号: '${raw.version}'`,
          `Could not parse MongoDB version: '${raw.version}'`,
        ),
      );
    }
    return {
      version: parsedVer,
      topology: inferTopology(raw.hello),
      ...(raw.hello.setName ? { replicaSetName: raw.hello.setName } : {}),
      ...(raw.hello.hosts.length > 0
        ? { replicaSetHosts: raw.hello.hosts }
        : {}),
      isWritablePrimary: raw.hello.isWritablePrimary,
      isSecondary: raw.hello.secondary,
      ...(raw.hello.primary ? { primaryHost: raw.hello.primary } : {}),
      ...(Array.isArray(raw.allDatabaseNames)
        ? { allDatabaseNames: raw.allDatabaseNames }
        : {}),
      databases: raw.databases,
    };
  } catch (err) {
    if (side === 'source') {
      const msg = err instanceof Error ? err.message : String(err);
      const wireErr = classifyWireProtocolError(msg, locale);
      if (wireErr !== null) throw wireErr;
    }
    throw err;
  }
};

export const isImplicitTimeseriesIndex = (
  coll: MongoCollectionInfo,
  idx: MongoIndexInfo,
): boolean => {
  if (coll.type !== 'timeseries') return false;
  const ts = coll.options.timeseries;
  const timeField =
    ts && typeof ts.timeField === 'string' ? ts.timeField : undefined;
  const metaField =
    ts && typeof ts.metaField === 'string' ? ts.metaField : undefined;
  if (!timeField || !metaField) return false;
  const keyFields = Object.keys(idx.key);
  if (
    keyFields.length !== 2 ||
    keyFields[0] !== metaField ||
    keyFields[1] !== timeField ||
    idx.key[metaField] !== 1 ||
    idx.key[timeField] !== 1
  ) {
    return false;
  }
  if (idx.name !== `${metaField}_1_${timeField}_1`) return false;
  return (
    idx.partialFilterExpression === undefined &&
    idx.collation === undefined &&
    idx.sparse === undefined &&
    idx.unique === undefined &&
    idx.hidden === undefined &&
    idx.expireAfterSeconds === undefined
  );
};

/** 对比源与目标集合清单、文档总数与索引名称列表, 生成逐集合对账报告 */
export const compareDbCollections = (opts: {
  fromDb: string;
  toDb: string;
  expectedCollections: readonly MongoCollectionInfo[] | null;
  actualCollections: readonly MongoCollectionInfo[];
  verifiedWithUser: string;
  verifiedWithAuthSource: string;
  noIndexRestore: boolean;
}): DbReconcileReport => {
  const actualMap = new Map<string, MongoCollectionInfo>();
  for (const c of opts.actualCollections) actualMap.set(c.name, c);

  if (opts.expectedCollections === null) {
    // 离线归档且无法预知集合清单时, 汇报目标实测清单 (同时已验证目标业务账号权限连通)
    const entries: CollectionReconcileEntry[] = opts.actualCollections.map(
      (c) => {
        const names = c.indexes.map((i) => i.name).sort();
        return {
          collection: c.name,
          type: c.type,
          expectedDocs: c.docCount,
          actualDocs: c.docCount,
          expectedIndexCount: names.length,
          actualIndexCount: names.length,
          expectedIndexNames: names,
          actualIndexNames: names,
          missingIndexes: [],
          extraIndexes: [],
          docsMatched: true,
          indexesMatched: true,
          ok: true,
        };
      },
    );
    return {
      fromDb: opts.fromDb,
      toDb: opts.toDb,
      verifiedWithUser: opts.verifiedWithUser,
      verifiedWithAuthSource: opts.verifiedWithAuthSource,
      ok: true,
      missingCollections: [],
      extraCollections: [],
      collections: entries,
    };
  }

  const expectedMap = new Map<string, MongoCollectionInfo>();
  for (const c of opts.expectedCollections) expectedMap.set(c.name, c);

  const missingCollections = opts.expectedCollections
    .map((c) => c.name)
    .filter((name) => !actualMap.has(name))
    .sort();
  const extraCollections = opts.actualCollections
    .map((c) => c.name)
    .filter((name) => !expectedMap.has(name))
    .sort();

  const entries: CollectionReconcileEntry[] = [];
  for (const exp of opts.expectedCollections) {
    const act = actualMap.get(exp.name);
    const expIndexNames = opts.noIndexRestore
      ? exp.indexes
          .filter(
            (i) =>
              i.name === '_id_' ||
              i.clustered === true ||
              isImplicitTimeseriesIndex(exp, i),
          )
          .map((i) => i.name)
          .sort()
      : exp.indexes.map((i) => i.name).sort();
    const actIndexNames = act ? act.indexes.map((i) => i.name).sort() : [];
    const expSet = new Set(expIndexNames);
    const actSet = new Set(actIndexNames);
    const missingIndexes = expIndexNames.filter((n) => !actSet.has(n));
    const extraIndexes = actIndexNames.filter((n) => !expSet.has(n));
    const actualDocs = act ? act.docCount : null;
    const docsMatched =
      exp.type === 'view'
        ? act !== undefined
        : act !== undefined && exp.docCount === actualDocs;
    const indexesMatched =
      exp.type === 'view'
        ? true
        : missingIndexes.length === 0 &&
          extraIndexes.length === 0 &&
          expIndexNames.length === actIndexNames.length;
    entries.push({
      collection: exp.name,
      type: exp.type,
      expectedDocs: exp.docCount,
      actualDocs,
      expectedIndexCount: expIndexNames.length,
      actualIndexCount: actIndexNames.length,
      expectedIndexNames: expIndexNames,
      actualIndexNames: actIndexNames,
      missingIndexes,
      extraIndexes,
      docsMatched,
      indexesMatched,
      ok: act !== undefined && docsMatched && indexesMatched,
    });
  }

  const ok = missingCollections.length === 0 && entries.every((e) => e.ok);

  return {
    fromDb: opts.fromDb,
    toDb: opts.toDb,
    verifiedWithUser: opts.verifiedWithUser,
    verifiedWithAuthSource: opts.verifiedWithAuthSource,
    ok,
    missingCollections,
    extraCollections,
    collections: entries,
  };
};

/** 使用目标业务账号连接并执行逐集合对账验真 */
export const verifyTargetDbWithAppAccount = async (opts: {
  backend: ToolBackend;
  verifyUri: string;
  fromDb: string;
  toDb: string;
  verifiedWithUser: string;
  verifiedWithAuthSource: string;
  expectedCollections: readonly MongoCollectionInfo[] | null;
  noIndexRestore: boolean;
  secrets: readonly string[];
}): Promise<DbReconcileReport> => {
  const res = await opts.backend.runMongoshJson<{
    db: string;
    collections: MongoCollectionInfo[];
  }>({
    uri: opts.verifyUri,
    script: buildAppAccountVerifyScript(opts.toDb),
    secrets: opts.secrets,
    side: 'target',
  });
  return compareDbCollections({
    fromDb: opts.fromDb,
    toDb: opts.toDb,
    expectedCollections: opts.expectedCollections,
    actualCollections: res.collections,
    verifiedWithUser: opts.verifiedWithUser,
    verifiedWithAuthSource: opts.verifiedWithAuthSource,
    noIndexRestore: opts.noIndexRestore,
  });
};

/** 在 `--strip-deprecated-index-options` 模式下, 按净化后的 `v: 2` 规格重建非 `_id_` 二级索引 */
export const recreateSanitizedDbIndexes = async (opts: {
  backend: ToolBackend;
  adminUri: string;
  toDb: string;
  sourceCollections: readonly MongoCollectionInfo[];
  secrets: readonly string[];
}): Promise<number> => {
  const specsByCollection: Array<{
    collection: string;
    indexes: Array<{
      key: Record<string, unknown>;
      options: Record<string, unknown>;
    }>;
  }> = [];
  for (const coll of opts.sourceCollections) {
    if (coll.type === 'view') continue;
    const cleaned = coll.indexes
      .filter((idx: MongoIndexInfo) => !isImplicitTimeseriesIndex(coll, idx))
      .map((idx: MongoIndexInfo) =>
        sanitizeIndexSpecForCreate(idx, coll.options.collation),
      )
      .filter((x): x is NonNullable<typeof x> => x !== null);
    if (cleaned.length > 0) {
      specsByCollection.push({ collection: coll.name, indexes: cleaned });
    }
  }
  if (specsByCollection.length === 0) return 0;
  const res = await opts.backend.runMongoshJson<{
    ok: boolean;
    created: Array<{ collection: string; name: string }>;
  }>({
    uri: opts.adminUri,
    script: buildRecreateIndexesScript(opts.toDb, specsByCollection),
    secrets: opts.secrets,
    side: 'target',
  });
  return res.created.length;
};

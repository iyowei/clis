/**
 * MongoDB 跨版本兼容性矩阵、索引与元数据风险扫描器、`mongorestore` 跨版本 Warning 过滤器
 * 与 `--strip-deprecated-index-options` 索引规格净化器。
 */
import { type CoddLocale, loc } from './locale.ts';
import {
  MigrateError,
  type MigrateRiskItem,
  type MongoCollectionInfo,
  type MongoIndexInfo,
  type MongoSemver,
} from './migrate-types.ts';

const SEMVER_RE = /(\d+)\.(\d+)(?:\.(\d+))?/;
const WIRE_COMPAT_ERROR_RE =
  /OP_QUERY|Unsupported OP_QUERY|wire version|incompatible wire|Server at .* reports maximum wire version|legacy opcode/i;
const CROSS_VERSION_WARNING_RE =
  /WARNING:\s*Cross-version dump\s*&\s*restore is unsupported|cross-version.*unsupported/i;

/** 解析 MongoDB 版本串 (如 `4.4.29` / `7.0.14` / `9.0.8-rc0`) */
export const parseMongoVersion = (raw: string): MongoSemver | null => {
  const m = SEMVER_RE.exec(raw.trim());
  if (m === null) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: m[3] !== undefined ? Number(m[3]) : 0,
    raw: raw.trim(),
  };
};

export const compareMongoVersion = (a: MongoSemver, b: MongoSemver): number => {
  if (a.major !== b.major) return a.major - b.major;
  if (a.minor !== b.minor) return a.minor - b.minor;
  return a.patch - b.patch;
};

const MIN_LIVE_SOURCE_VERSION: MongoSemver = {
  major: 4,
  minor: 4,
  patch: 0,
  raw: '4.4.0',
};

const offlineArchiveGuide = (
  versionLabel: string,
  locale?: CoddLocale,
): string =>
  loc(
    locale,
    `源 MongoDB 版本 (${versionLabel}) 低于 4.4 实时迁移下限 (现代 mongosh 与 Database Tools 100.x 已移除旧版 OP_QUERY 线协议)。请在源主机使用对应旧版 mongodump 导出归档后改走离线迁移:\n  1) 源主机导出: mongodump --db=<源库名> --archive=<文件名>.archive.gz --gzip\n  2) 传回本机后执行: codd migrate --from-archive <文件名>.archive.gz --from-db <源库名> --to <deploy.json|目标URI>`,
    `Source MongoDB version (${versionLabel}) is below the supported live-migration minimum (4.4; modern mongosh and Database Tools 100.x dropped legacy OP_QUERY wire protocol). Export on the source host with its native mongodump and migrate offline:\n  1) On source host: mongodump --db=<sourceDb> --archive=<file>.archive.gz --gzip\n  2) Then run: codd migrate --from-archive <file>.archive.gz --from-db <sourceDb> --to <deploy.json|targetUri>`,
  );

/** 硬性校验实时源库版本 >= 4.4; 低于 4.4 直接报错并引导走 `--from-archive` */
export const assertSupportedSourceVersion = (
  version: MongoSemver,
  locale?: CoddLocale,
): void => {
  if (compareMongoVersion(version, MIN_LIVE_SOURCE_VERSION) < 0) {
    throw new MigrateError(
      'UNSUPPORTED_SOURCE_VERSION',
      offlineArchiveGuide(version.raw, locale),
      { sourceVersion: version.raw, minSupportedVersion: '4.4.0' },
    );
  }
};

/** 识别底层 `OP_QUERY` / wire version 协议不兼容报错并包装为友好引导 */
export const classifyWireProtocolError = (
  rawErrorText: string,
  locale?: CoddLocale,
): MigrateError | null => {
  if (!WIRE_COMPAT_ERROR_RE.test(rawErrorText)) return null;
  return new MigrateError(
    'UNSUPPORTED_SOURCE_VERSION',
    offlineArchiveGuide('< 4.4 / legacy wire protocol', locale),
    { wireProtocolIncompatible: true },
  );
};

/** 判断某行 `mongorestore` stderr 是否为预期的跨版本 Warning (不得误判为失败) */
export const isCrossVersionRestoreWarning = (line: string): boolean =>
  CROSS_VERSION_WARNING_RE.test(line);

/** 从 `mongorestore` stderr 提取预期跨版本 Warning 行并过滤噪声 */
export const extractCrossVersionWarnings = (stderrText: string): string[] => {
  const warnings: string[] = [];
  for (const rawLine of stderrText.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed && isCrossVersionRestoreWarning(trimmed)) {
      warnings.push(trimmed);
    }
  }
  return warnings;
};

const BLOCKING_DEPRECATED_INDEX_OPTS = [
  'dropDups',
  'safe',
  'bucketSize',
] as const;

const isGeoHaystackIndex = (idx: MongoIndexInfo): boolean =>
  Object.values(idx.key).some((v) => v === 'geoHaystack');

const is2dsphereIndex = (idx: MongoIndexInfo): boolean =>
  Object.values(idx.key).some((v) => v === '2dsphere');

const inspectIndexRisks = (opts: {
  db: string;
  collName: string;
  idx: MongoIndexInfo;
  targetVersion: MongoSemver;
  stripDeprecatedIndexOptions: boolean;
  noIndexRestore: boolean;
  locale?: CoddLocale;
  risks: MigrateRiskItem[];
}): void => {
  const {
    db,
    collName,
    idx,
    targetVersion,
    stripDeprecatedIndexOptions,
    noIndexRestore,
    locale,
    risks,
  } = opts;
  if (idx.name === '_id_') return;

  if (isGeoHaystackIndex(idx) && targetVersion.major >= 5) {
    risks.push({
      severity: noIndexRestore ? 'warn' : 'block',
      code: 'INDEX_GEOHAYSTACK_REMOVED',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 的索引 '${idx.name}' 使用了 geoHaystack (已在 MongoDB 5.0 彻底移除)`,
        `Index '${idx.name}' on '${db}.${collName}' uses geoHaystack (removed in MongoDB 5.0)`,
      ),
      suggestion: loc(
        locale,
        '请将该索引改为 2d 或 2dsphere, 或传入 --no-index-restore 先迁移数据再在目标库人工重建索引',
        'Replace with a 2d or 2dsphere index, or pass --no-index-restore to restore data first and rebuild indexes manually',
      ),
    });
  }

  if (idx.v !== undefined && idx.v < 2 && targetVersion.major >= 4) {
    const mitigated = stripDeprecatedIndexOptions || noIndexRestore;
    risks.push({
      severity: mitigated ? 'warn' : 'block',
      code: 'INDEX_V1_LEGACY',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 的索引 '${idx.name}' 为旧版 v: 1 格式 (高版本 MongoDB 已废弃 v: 1 索引)`,
        `Index '${idx.name}' on '${db}.${collName}' uses legacy v: 1 format (deprecated/unsupported in newer MongoDB)`,
      ),
      suggestion: loc(
        locale,
        '请传入 --strip-deprecated-index-options 自动按 v: 2 重建索引, 或传 --no-index-restore 后手工建索引',
        'Pass --strip-deprecated-index-options to rebuild sanitized v: 2 indexes, or pass --no-index-restore',
      ),
    });
  }

  const badOpts: string[] = [];
  for (const optKey of BLOCKING_DEPRECATED_INDEX_OPTS) {
    if (idx[optKey] !== undefined) badOpts.push(optKey);
  }
  if (badOpts.length > 0) {
    const mitigated = stripDeprecatedIndexOptions || noIndexRestore;
    risks.push({
      severity: mitigated ? 'warn' : 'block',
      code: 'INDEX_DEPRECATED_OPTIONS',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 的索引 '${idx.name}' 包含高版本已移除/不兼容选项: ${badOpts.join(', ')}`,
        `Index '${idx.name}' on '${db}.${collName}' contains removed/incompatible options: ${badOpts.join(', ')}`,
      ),
      suggestion: loc(
        locale,
        '请传入 --strip-deprecated-index-options 自动剥离废弃选项后重建索引, 或传 --no-index-restore',
        'Pass --strip-deprecated-index-options to strip deprecated options and recreate indexes, or pass --no-index-restore',
      ),
    });
  }

  if (idx.background !== undefined) {
    risks.push({
      severity: 'info',
      code: 'INDEX_BACKGROUND_IGNORED',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 的索引 '${idx.name}' 带有 background 选项 (MongoDB 4.2+ 默认混合构建并忽略该选项)`,
        `Index '${idx.name}' on '${db}.${collName}' specifies deprecated 'background' option (ignored by MongoDB 4.2+)`,
      ),
    });
  }

  if (is2dsphereIndex(idx)) {
    risks.push({
      severity: 'warn',
      code: 'INDEX_2DSPHERE_STRICT_GEOJSON',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 含 2dsphere 地理索引 '${idx.name}': 高版本 MongoDB 对 GeoJSON 几何拓扑校验更严格`,
        `Collection '${db}.${collName}' has 2dsphere index '${idx.name}': newer MongoDB enforces stricter GeoJSON validation`,
      ),
    });
  }

  if (idx.collation !== undefined) {
    risks.push({
      severity: 'warn',
      code: 'INDEX_COLLATION_ICU',
      db,
      collection: collName,
      index: idx.name,
      message: loc(
        locale,
        `集合 '${db}.${collName}' 的索引 '${idx.name}' 指定了自定义 Collation: 跨大版本升级 ICU 库可能影响排序与唯一键判重`,
        `Index '${idx.name}' on '${db}.${collName}' specifies custom collation; ICU upgrades across major versions can affect sort order and uniqueness`,
      ),
    });
  }
};

/** 对源库全部集合、索引与跨版本元数据执行前置风险扫描 */
export const analyzeCrossVersionRisks = (opts: {
  sourceVersion?: MongoSemver;
  targetVersion: MongoSemver;
  collectionsByDb: Readonly<Record<string, readonly MongoCollectionInfo[]>>;
  renamedDbs: ReadonlySet<string>;
  stripDeprecatedIndexOptions: boolean;
  noIndexRestore: boolean;
  locale?: CoddLocale;
}): MigrateRiskItem[] => {
  const {
    sourceVersion,
    targetVersion,
    collectionsByDb,
    renamedDbs,
    stripDeprecatedIndexOptions,
    noIndexRestore,
    locale,
  } = opts;
  const risks: MigrateRiskItem[] = [];

  if (
    sourceVersion !== undefined &&
    targetVersion.major < sourceVersion.major
  ) {
    risks.push({
      severity: 'warn',
      code: 'MAJOR_VERSION_DOWNGRADE',
      message: loc(
        locale,
        `检测到跨大版本降级 (${sourceVersion.raw} -> ${targetVersion.raw}): 高版本特有索引/BSON/校验特性可能在低版本目标库不兼容`,
        `Major version downgrade detected (${sourceVersion.raw} -> ${targetVersion.raw}): newer BSON/index/validator features may fail on older target`,
      ),
    });
  }

  for (const [db, colls] of Object.entries(collectionsByDb)) {
    for (const coll of colls) {
      if (/[\s*$\\]/.test(coll.name)) {
        risks.push({
          severity: 'info',
          code: 'COLLECTION_SPECIAL_NAME',
          db,
          collection: coll.name,
          message: loc(
            locale,
            `集合 '${db}.${coll.name}' 名称含空格或特殊字符, 已启用参数数组直传与命名空间精确转义`,
            `Collection '${db}.${coll.name}' contains whitespace or special characters; safe argv array and namespace escaping are enabled`,
          ),
        });
      }
      if (coll.type === 'view') {
        risks.push({
          severity: 'warn',
          code: 'COLLECTION_VIEW',
          db,
          collection: coll.name,
          message: renamedDbs.has(db)
            ? loc(
                locale,
                `视图 '${db}.${coll.name}' 将随库改名迁移: 若管道含跨库 $lookup/$graphLookup 引用旧库名, 迁移后需手动更新定义`,
                `View '${db}.${coll.name}' is being migrated with a DB rename: review $lookup/$graphLookup pipelines for hardcoded old DB names`,
              )
            : loc(
                locale,
                `检测到视图 '${db}.${coll.name}': 跨大版本升级时请注意聚合阶段语义变化`,
                `Detected view '${db}.${coll.name}': verify aggregation stage compatibility across major versions`,
              ),
        });
      }
      if (coll.type === 'timeseries' || coll.options.timeseries !== undefined) {
        risks.push({
          severity: 'warn',
          code: 'COLLECTION_TIMESERIES',
          db,
          collection: coll.name,
          message: loc(
            locale,
            `检测到 Time-Series 集合 '${db}.${coll.name}': 跨大版本恢复时请重点核对桶集合与粒度配置`,
            `Detected Time-Series collection '${db}.${coll.name}': verify bucket format and granularity across major versions`,
          ),
        });
      }
      if (coll.options.capped === true) {
        risks.push({
          severity: 'warn',
          code: 'COLLECTION_CAPPED',
          db,
          collection: coll.name,
          message: loc(
            locale,
            `检测到 Capped 固定集合 '${db}.${coll.name}': 恢复后请确认文档上限与写入顺序`,
            `Detected capped collection '${db}.${coll.name}': verify size/max caps and natural ordering after restore`,
          ),
        });
      }
      if (coll.options.validator !== undefined) {
        risks.push({
          severity: 'warn',
          code: 'COLLECTION_VALIDATOR',
          db,
          collection: coll.name,
          message: loc(
            locale,
            `集合 '${db}.${coll.name}' 配置了 Collection Validator ($jsonSchema): 若历史存量文档违反高版本严格校验可能导致恢复中断`,
            `Collection '${db}.${coll.name}' defines a Collection Validator: legacy documents violating stricter validation on target may fail restore`,
          ),
        });
      }
      if (coll.options.collation !== undefined) {
        risks.push({
          severity: 'warn',
          code: 'COLLECTION_COLLATION',
          db,
          collection: coll.name,
          message: loc(
            locale,
            `集合 '${db}.${coll.name}' 指定了默认 Collation: 跨大版本 ICU 变更可能影响排序结果`,
            `Collection '${db}.${coll.name}' specifies a default collation; ICU version changes across major releases may alter sort order`,
          ),
        });
      }

      for (const idx of coll.indexes) {
        inspectIndexRisks({
          db,
          collName: coll.name,
          idx,
          targetVersion,
          stripDeprecatedIndexOptions,
          noIndexRestore,
          locale,
          risks,
        });
      }
    }
  }

  return risks;
};

const ALLOWED_CREATE_INDEX_OPT_KEYS = new Set([
  'name',
  'unique',
  'sparse',
  'expireAfterSeconds',
  'partialFilterExpression',
  'collation',
  'weights',
  'default_language',
  'language_override',
  'textIndexVersion',
  '2dsphereIndexVersion',
  'bits',
  'min',
  'max',
  'hidden',
  'wildcardProjection',
  'storageEngine',
]);

const reconstructIndexKey = (
  idx: MongoIndexInfo,
): Record<string, unknown> | null => {
  if (idx.key._fts !== 'text') {
    const copy = { ...idx.key };
    return Object.keys(copy).length > 0 ? copy : null;
  }
  const weightsObj =
    idx.weights !== undefined &&
    idx.weights !== null &&
    typeof idx.weights === 'object' &&
    !Array.isArray(idx.weights)
      ? (idx.weights as Record<string, unknown>)
      : null;
  const weightFields = weightsObj ? Object.keys(weightsObj) : [];
  if (weightFields.length === 0) return null;

  const key: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(idx.key)) {
    if (k === '_fts' && v === 'text') {
      for (const field of weightFields) {
        key[field] = 'text';
      }
    } else if (k === '_ftsx') {
      continue;
    } else {
      key[k] = v;
    }
  }
  return Object.keys(key).length > 0 ? key : null;
};

/** 净化旧索引定义用于 `--strip-deprecated-index-options` 模式下的 `createIndexes` 重建 (还原文本索引键、跳过 `_id_` 与 clustered 索引、在非 simple 默认排序规则集合上为文本索引补齐 `collation: { locale: 'simple' }`、剔除 `v: 1` / 低版 `textIndexVersion` & `2dsphereIndexVersion` / `ns` / `dropDups` / `safe` / `background` / `bucketSize`) */
export const sanitizeIndexSpecForCreate = (
  idx: MongoIndexInfo,
  collectionCollation?: Record<string, unknown>,
): {
  key: Record<string, unknown>;
  options: Record<string, unknown>;
} | null => {
  if (
    idx.name === '_id_' ||
    idx.clustered === true ||
    isGeoHaystackIndex(idx)
  ) {
    return null;
  }
  const key = reconstructIndexKey(idx);
  if (key === null) return null;

  const options: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(idx)) {
    if (v === undefined) continue;
    if (!ALLOWED_CREATE_INDEX_OPT_KEYS.has(k)) continue;
    if (k === 'textIndexVersion' || k === '2dsphereIndexVersion') {
      if (typeof v !== 'number' || v < 3) continue;
    }
    if (
      k === 'collation' &&
      v !== null &&
      typeof v === 'object' &&
      !Array.isArray(v)
    ) {
      const { version: _ignoredVersion, ...rest } = v as Record<
        string,
        unknown
      >;
      options[k] = rest;
      continue;
    }
    options[k] = v;
  }
  if (
    idx.key._fts === 'text' &&
    options.collation === undefined &&
    collectionCollation !== undefined &&
    collectionCollation.locale !== 'simple'
  ) {
    options.collation = { locale: 'simple' };
  }
  return { key, options };
};

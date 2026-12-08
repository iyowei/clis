/**
 * 命名空间映射、系统库硬拦截、集合过滤与 `mongorestore` 特殊字符转义模块。
 * 约束:
 * - 绝对禁止源或目标指向系统库 (`admin` / `local` / `config`);
 * - 集合名严禁按空白分词, 完整保留空格 (`invite codes`) 并对 `*` / `$` / `\` 做精确转义。
 */
import { type CoddLocale, loc } from './locale.ts';
import {
  type DbMapping,
  MigrateError,
  type MongoCollectionInfo,
} from './migrate-types.ts';

export const SYSTEM_DBS: ReadonlySet<string> = new Set([
  'admin',
  'local',
  'config',
]);

const FORBIDDEN_DB_CHARS_RE = /[/\\." $*<>:|?\0\r\n\t]/;

/** 校验迁移库名合法性并硬拦截系统保留库 (`admin` / `local` / `config`) */
export const validateDbNameForMigrate = (
  db: string,
  role: 'source' | 'target',
  locale?: CoddLocale,
): string => {
  const roleLabel =
    role === 'source'
      ? loc(locale, '源数据库', 'source database')
      : loc(locale, '目标数据库', 'target database');
  if (!db || db.trim() === '') {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `${roleLabel}名不能为空`,
        `${roleLabel} name must not be empty`,
      ),
    );
  }
  if (SYSTEM_DBS.has(db.toLowerCase())) {
    throw new MigrateError(
      'SYSTEM_DB_FORBIDDEN',
      loc(
        locale,
        `禁止迁移系统库: ${roleLabel}不能指向 '${db}' (已硬拦截 admin / local / config)`,
        `System database migration is forbidden: ${roleLabel} cannot be '${db}' (admin / local / config are blocked)`,
      ),
    );
  }
  if (Buffer.byteLength(db, 'utf8') > 63 || FORBIDDEN_DB_CHARS_RE.test(db)) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `${roleLabel}名 '${db}' 非法 (长度须为 1-63 字节且不含空白或 /\\."$*<>:|?)`,
        `Invalid ${roleLabel} name '${db}' (must be 1-63 bytes without whitespace or /\\."$*<>:|?)`,
      ),
    );
  }
  return db;
};

/** 解析并校验单库 (`--from-db` / `--to-db`) 或多库 (`--map src=dst`) 映射列表 */
export const parseDbMappings = (opts: {
  fromDb?: string;
  toDb?: string;
  maps?: readonly string[];
  defaultFromDb?: string;
  locale?: CoddLocale;
}): DbMapping[] => {
  const { fromDb, toDb, maps, defaultFromDb, locale } = opts;
  const hasMaps = maps !== undefined && maps.length > 0;
  if (hasMaps && (fromDb !== undefined || toDb !== undefined)) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        '--map 与 --from-db / --to-db 互斥, 请二选一',
        '--map cannot be combined with --from-db or --to-db',
      ),
    );
  }

  if (hasMaps) {
    const out: DbMapping[] = [];
    const seenFrom = new Set<string>();
    const seenTo = new Set<string>();
    for (const raw of maps) {
      const eqIdx = raw.indexOf('=');
      if (
        eqIdx <= 0 ||
        eqIdx === raw.length - 1 ||
        raw.indexOf('=', eqIdx + 1) !== -1
      ) {
        throw new MigrateError(
          'INVALID_ARGUMENT',
          loc(
            locale,
            `--map 格式非法 '${raw}', 必须为 <源库名>=<目标库名> (例如 --map huso=links)`,
            `Invalid --map entry '${raw}'; expected <sourceDb>=<targetDb> (e.g. --map huso=links)`,
          ),
        );
      }
      const src = validateDbNameForMigrate(
        raw.slice(0, eqIdx),
        'source',
        locale,
      );
      const dst = validateDbNameForMigrate(
        raw.slice(eqIdx + 1),
        'target',
        locale,
      );
      if (seenFrom.has(src)) {
        throw new MigrateError(
          'INVALID_ARGUMENT',
          loc(
            locale,
            `--map 中存在重复的源库名: '${src}'`,
            `Duplicate source database in --map: '${src}'`,
          ),
        );
      }
      if (seenTo.has(dst)) {
        throw new MigrateError(
          'INVALID_ARGUMENT',
          loc(
            locale,
            `--map 中存在重复的目标库名: '${dst}' (禁止将多个源库合并写入同一目标库)`,
            `Duplicate target database in --map: '${dst}' (merging multiple sources into one target DB is disallowed)`,
          ),
        );
      }
      seenFrom.add(src);
      seenTo.add(dst);
      out.push({ fromDb: src, toDb: dst });
    }
    return out;
  }

  const resolvedFrom = fromDb ?? defaultFromDb;
  if (!resolvedFrom) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        '缺少源数据库名: 请传入 --from-db <db>、--map <src=dst> 或在 --from URI 路径中指定库名',
        'Missing source database: pass --from-db <db>, --map <src=dst>, or include a database name in the --from URI path',
      ),
    );
  }
  const src = validateDbNameForMigrate(resolvedFrom, 'source', locale);
  const dst = validateDbNameForMigrate(toDb ?? src, 'target', locale);
  return [{ fromDb: src, toDb: dst }];
};

/**
 * 转义 `mongorestore` `--nsInclude` / `--nsExclude` / `--nsFrom` / `--nsTo` 中的字面量字符:
 * 按 MongoDB Database Tools 规范, 命名空间模式中仅 `\`、`*`、`$` 具有特殊含义;
 * 空格、点、连字符与 Unicode 字符原样保留 (经 `spawn` 参数数组直传, 不走 Shell)。
 */
export const escapeNsPattern = (literal: string): string =>
  literal
    .replaceAll('\\', '\\\\')
    .replaceAll('*', '\\*')
    .replaceAll('$', '\\$');

/** 将可能含通配符 `*` 的用户集合过滤模式转为 `mongorestore` 模式 (保留未转义 `*`, 转义 `\` 与 `$`) */
export const escapeUserWildcardPattern = (pattern: string): string => {
  let out = '';
  for (let i = 0; i < pattern.length; i += 1) {
    const ch = pattern[i]!;
    if (ch === '\\') {
      const next = pattern[i + 1];
      if (next === '*' || next === '$' || next === '\\') {
        out += `\\${next}`;
        i += 1;
      } else {
        out += '\\\\';
      }
    } else if (ch === '$') {
      out += '\\$';
    } else {
      out += ch;
    }
  }
  return out;
};

interface ParsedCollectionFilter {
  targetDb?: string;
  collPattern: string;
  regex: RegExp;
}

const globPatternToRegExp = (pattern: string): RegExp => {
  let re = '^';
  for (let i = 0; i < pattern.length; i += 1) {
    const ch = pattern[i]!;
    if (ch === '\\' && i + 1 < pattern.length) {
      const next = pattern[i + 1]!;
      re += next.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      i += 1;
      continue;
    }
    if (ch === '*') {
      re += '.*';
    } else {
      re += ch.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }
  }
  re += '$';
  return new RegExp(re);
};

/**
 * 解析集合过滤表达式: 若前缀匹配已知源库名 (`<knownDb>.<coll>`) 则限定到该库,
 * 否则视为集合名本身 (确保 GridFS `fs.files` 或带空格 `invite codes` 不被误拆为库名)。
 */
const parseCollectionFilter = (
  raw: string,
  knownSrcDbs: ReadonlySet<string>,
): ParsedCollectionFilter => {
  const dotIdx = raw.indexOf('.');
  if (dotIdx > 0) {
    const prefix = raw.slice(0, dotIdx);
    const rest = raw.slice(dotIdx + 1);
    if (knownSrcDbs.has(prefix) && rest.length > 0) {
      return {
        targetDb: prefix,
        collPattern: rest,
        regex: globPatternToRegExp(rest),
      };
    }
  }
  return { collPattern: raw, regex: globPatternToRegExp(raw) };
};

const matchesAnyFilter = (
  db: string,
  collName: string,
  filters: readonly ParsedCollectionFilter[],
): boolean =>
  filters.some(
    (f) =>
      (f.targetDb === undefined || f.targetDb === db) && f.regex.test(collName),
  );

const IGNORED_SYSTEM_COLLECTION_PREFIXES = [
  'system.profile',
  'system.users',
  'system.roles',
  'system.version',
  'system.js',
] as const;

export const isIgnoredSystemCollection = (name: string): boolean =>
  IGNORED_SYSTEM_COLLECTION_PREFIXES.some(
    (p) => name === p || name.startsWith(`${p}.`),
  );

/** 按 `--include` / `--exclude` 过滤单个源库下的集合列表 (绝不按空白分词) */
export const filterDbCollections = (opts: {
  fromDb: string;
  collections: readonly MongoCollectionInfo[];
  knownSrcDbs: ReadonlySet<string>;
  includePatterns?: readonly string[];
  excludePatterns?: readonly string[];
}): MongoCollectionInfo[] => {
  const inc = (opts.includePatterns ?? []).map((p) =>
    parseCollectionFilter(p, opts.knownSrcDbs),
  );
  const exc = (opts.excludePatterns ?? []).map((p) =>
    parseCollectionFilter(p, opts.knownSrcDbs),
  );
  return opts.collections.filter((coll) => {
    if (isIgnoredSystemCollection(coll.name)) return false;
    if (inc.length > 0 && !matchesAnyFilter(opts.fromDb, coll.name, inc)) {
      return false;
    }
    if (exc.length > 0 && matchesAnyFilter(opts.fromDb, coll.name, exc)) {
      return false;
    }
    return true;
  });
};

/**
 * 为单库恢复构造安全的 `mongorestore` 命名空间参数数组 (`--nsInclude` / `--nsExclude` / `--nsFrom` / `--nsTo`)。
 * 优先按 Preflight 发现的精确集合名生成精确转义参数 (在带过滤时彻底杜绝误匹配其它集合);
 * 整库迁移时使用 `<escapedFromDb>.*` 并在改名时配对 `--nsFrom` / `--nsTo`, 同时排除 `system.profile`/`system.users` 等内部表。
 */
export const buildMongorestoreNsArgs = (opts: {
  mapping: DbMapping;
  knownSrcDbs: ReadonlySet<string>;
  discoveredCollections?: readonly MongoCollectionInfo[];
  includePatterns?: readonly string[];
  excludePatterns?: readonly string[];
}): string[] => {
  const {
    mapping,
    knownSrcDbs,
    discoveredCollections,
    includePatterns = [],
    excludePatterns = [],
  } = opts;
  const escSrc = escapeNsPattern(mapping.fromDb);
  const escDst = escapeNsPattern(mapping.toDb);
  const renamed = mapping.fromDb !== mapping.toDb;
  const args: string[] = [];

  const allIncFilters = includePatterns.map((p) =>
    parseCollectionFilter(p, knownSrcDbs),
  );
  const incFilters = allIncFilters.filter(
    (f) => f.targetDb === undefined || f.targetDb === mapping.fromDb,
  );
  const excFilters = excludePatterns
    .map((p) => parseCollectionFilter(p, knownSrcDbs))
    .filter((f) => f.targetDb === undefined || f.targetDb === mapping.fromDb);

  // 若用户传入了 --include 且全部限定在其它库, 本库无任何匹配集合, 返回空数组供上层跳过恢复
  if (allIncFilters.length > 0 && incFilters.length === 0) {
    return [];
  }

  const hasFilters = allIncFilters.length > 0 || excFilters.length > 0;

  if (hasFilters && discoveredCollections !== undefined) {
    for (const coll of discoveredCollections) {
      const escColl = escapeNsPattern(coll.name);
      args.push(`--nsInclude=${escSrc}.${escColl}`);
      if (renamed) {
        args.push(`--nsFrom=${escSrc}.${escColl}`);
        args.push(`--nsTo=${escDst}.${escColl}`);
      }
      if (coll.type === 'timeseries') {
        const escBucket = escapeNsPattern(`system.buckets.${coll.name}`);
        args.push(`--nsInclude=${escSrc}.${escBucket}`);
        if (renamed) {
          args.push(`--nsFrom=${escSrc}.${escBucket}`);
          args.push(`--nsTo=${escDst}.${escBucket}`);
        }
      }
    }
    return args;
  }

  if (incFilters.length > 0) {
    for (const f of incFilters) {
      args.push(
        `--nsInclude=${escSrc}.${escapeUserWildcardPattern(f.collPattern)}`,
      );
    }
  } else {
    args.push(`--nsInclude=${escSrc}.*`);
  }

  for (const sys of IGNORED_SYSTEM_COLLECTION_PREFIXES) {
    args.push(`--nsExclude=${escSrc}.${sys}`);
  }
  for (const f of excFilters) {
    args.push(
      `--nsExclude=${escSrc}.${escapeUserWildcardPattern(f.collPattern)}`,
    );
  }

  if (renamed) {
    args.push(`--nsFrom=${escSrc}.*`);
    args.push(`--nsTo=${escDst}.*`);
  }

  return args;
};

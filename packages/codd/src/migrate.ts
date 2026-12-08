/**
 * `@iyowei/codd` 数据库迁移 (`codd migrate`) 公开编程 API 入口。
 *
 * 刻意通过显式类型签名包装全部辅助函数, 确保编译后的 `dist/migrate.d.ts`
 * 仅引用公开的 `./migrate-types.js` 与 `./locale.js`, 零泄漏内部实现 `.d.ts`。
 */
import type { CoddLocale } from './locale.ts';
import {
  assertNoOrphanCoddDatabases as assertNoOrphanCoddDatabasesImpl,
  loadCoddMigrationTarget as loadCoddMigrationTargetImpl,
} from './migrate-codd-target.ts';
import {
  analyzeCrossVersionRisks as analyzeCrossVersionRisksImpl,
  assertSupportedSourceVersion as assertSupportedSourceVersionImpl,
  extractCrossVersionWarnings as extractCrossVersionWarningsImpl,
  isCrossVersionRestoreWarning as isCrossVersionRestoreWarningImpl,
  parseMongoVersion as parseMongoVersionImpl,
} from './migrate-compat.ts';
import {
  buildMongorestoreNsArgs as buildMongorestoreNsArgsImpl,
  escapeNsPattern as escapeNsPatternImpl,
  parseDbMappings as parseDbMappingsImpl,
  validateDbNameForMigrate as validateDbNameForMigrateImpl,
} from './migrate-namespace.ts';
import { runMigratePipeline } from './migrate-pipeline.ts';
import type {
  DbMapping,
  MigrateOptions,
  MigrateResult,
  MigrateRiskItem,
  MongoCollectionInfo,
  MongoSemver,
  ParsedMongoUri,
  ResolvedCoddMigrationTarget,
} from './migrate-types.ts';
import {
  buildMongoConnectionUri as buildMongoConnectionUriImpl,
  parseMongoUri as parseMongoUriImpl,
  redactMongoUris as redactMongoUrisImpl,
} from './migrate-uri.ts';
import type { ParsedSshTarget } from './types.ts';

/** 执行 5 阶段安全数据库迁移 (`--dry-run` 在阶段 1 结束且零写入副作用) */
export const migrateDatabase = (
  options: MigrateOptions,
): Promise<MigrateResult> => runMigratePipeline(options);

/** 解析并校验标准 MongoDB URI (`mongodb://` / `mongodb+srv://`, 拒绝私有协议 URI) */
export const parseMongoUri = (
  rawUri: string,
  locale?: CoddLocale,
): ParsedMongoUri => parseMongoUriImpl(rawUri, locale);

/** 构造内部连接 URI (对用户名与密码执行 `encodeURIComponent`, 隧道场景自动补齐 `directConnection=true`) */
export const buildMongoConnectionUri = (opts: {
  parsed: ParsedMongoUri;
  username?: string;
  password?: string;
  authSource?: string;
  authMechanism?: string;
  database?: string;
  overrideHostPort?: { host: string; port: number };
  forceDirectConnection?: boolean;
}): string => buildMongoConnectionUriImpl(opts);

/** 对终端输出、错误信息与 JSON 中的所有 MongoDB URI 凭据段与明文密码打码为 `[**REDACTED**]` */
export const redactMongoUris = (
  text: string,
  extraSecrets?: readonly string[],
): string => redactMongoUrisImpl(text, extraSecrets);

/** 校验迁移数据库名并硬拦截系统保留库 (`admin` / `local` / `config`) */
export const validateDbNameForMigrate = (
  db: string,
  role: 'source' | 'target',
  locale?: CoddLocale,
): string => validateDbNameForMigrateImpl(db, role, locale);

/** 解析单库 (`--from-db`/`--to-db`) 或多库 (`--map src=dst`) 映射列表 */
export const parseDbMappings = (opts: {
  fromDb?: string;
  toDb?: string;
  maps?: readonly string[];
  defaultFromDb?: string;
  locale?: CoddLocale;
}): DbMapping[] => parseDbMappingsImpl(opts);

/** 转义 `mongorestore` 命名空间字面量中的 `\` / `*` / `$` (完整保留空格与特殊字符) */
export const escapeNsPattern = (literal: string): string =>
  escapeNsPatternImpl(literal);

/** 为单库恢复构造带精确转义的 `mongorestore` 命名空间参数数组 */
export const buildMongorestoreNsArgs = (opts: {
  mapping: DbMapping;
  knownSrcDbs: ReadonlySet<string>;
  discoveredCollections?: readonly MongoCollectionInfo[];
  includePatterns?: readonly string[];
  excludePatterns?: readonly string[];
}): string[] => buildMongorestoreNsArgsImpl(opts);

/** 只读加载 `codd` 目标清单与 `<stem>.lock.json` 并按优先级解析运行期凭据、执行孤儿库拦截 */
export const loadCoddMigrationTarget = (opts: {
  manifestPath: string;
  workDir?: string;
  lockFile?: string;
  sshTargetOverride?: string;
  hostOverride?: string;
  mappings: readonly DbMapping[];
  rootPassword?: string;
  appPasswords?: Record<string, string>;
  env?: Record<string, string | undefined>;
  allowMissingRootPassword?: boolean;
  readRemoteSecrets?: (args: {
    sshTarget: ParsedSshTarget;
    stackDir: string;
  }) => string | null;
  readK8sSecret?: (args: {
    namespace: string;
    secretName: string;
  }) => Record<string, string> | null;
  locale?: CoddLocale;
}): ResolvedCoddMigrationTarget => loadCoddMigrationTargetImpl(opts);

/** 校验目标库列表均存在于 `deploy.json` 的 `apps` 声明中 */
export const assertNoOrphanCoddDatabases = (
  mappings: readonly DbMapping[],
  declaredAppDbs: readonly string[],
  manifestPath: string,
  locale?: CoddLocale,
): void =>
  assertNoOrphanCoddDatabasesImpl(
    mappings,
    declaredAppDbs,
    manifestPath,
    locale,
  );

/** 解析 MongoDB 版本字符串 */
export const parseMongoVersion = (raw: string): MongoSemver | null =>
  parseMongoVersionImpl(raw);

/** 校验实时迁移源库版本 `>= 4.4`, 否则报错并引导离线 `--from-archive` 迁移 */
export const assertSupportedSourceVersion = (
  version: MongoSemver,
  locale?: CoddLocale,
): void => assertSupportedSourceVersionImpl(version, locale);

/** 扫描跨版本索引与集合元数据风险 */
export const analyzeCrossVersionRisks = (opts: {
  sourceVersion?: MongoSemver;
  targetVersion: MongoSemver;
  collectionsByDb: Readonly<Record<string, readonly MongoCollectionInfo[]>>;
  renamedDbs: ReadonlySet<string>;
  stripDeprecatedIndexOptions: boolean;
  noIndexRestore: boolean;
  locale?: CoddLocale;
}): MigrateRiskItem[] => analyzeCrossVersionRisksImpl(opts);

/** 判断 `mongorestore` stderr 行是否为预期跨版本 Warning (不得误判为失败) */
export const isCrossVersionRestoreWarning = (line: string): boolean =>
  isCrossVersionRestoreWarningImpl(line);

/** 提取 `mongorestore` stderr 中的全部跨版本 Warning 行 */
export const extractCrossVersionWarnings = (stderrText: string): string[] =>
  extractCrossVersionWarningsImpl(stderrText);

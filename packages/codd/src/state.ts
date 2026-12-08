/**
 * `@iyowei/codd` 无敏伴生锁与一次性高熵密钥工具 (委托 `@iyowei/db-state`, 异常统一收口为 `ConfigError`)。
 * 彻底移除旧版 `.codd-state/` 与 `*.credentials.txt`: 本地锁仅保存拓扑与账号名元数据, 零密码落盘。
 */
import { randomBytes } from 'node:crypto';

import {
  type CoddInstanceLockV2,
  DbStateError,
  assertSafeStateDir as dbAssertSafeDir,
  assertSafeStateFile as dbAssertSafeFile,
  deriveCompanionLockPath as dbDeriveCompanionLockPath,
  deriveGlobalOnlyLockPath as dbDeriveGlobalOnlyLockPath,
  joinRawUncollapsed as dbJoinRawUncollapsed,
  readInstanceLock as dbReadInstanceLock,
  readRegularTextFile as dbReadRegularTextFile,
  removeDirBestEffort as dbRemoveDirBestEffort,
  withFileLock as dbWithFileLock,
  writeFileAtomic as dbWriteFileAtomic,
  writeInstanceLock as dbWriteInstanceLock,
} from '@iyowei/db-state';

import { type CoddLocale, loc } from './locale.ts';
import { ConfigError, type InstanceLock } from './types.ts';

const wrapErr = <T>(fn: () => T): T => {
  try {
    return fn();
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
};

export const randomAlnumSecret = (bytes = 12): string =>
  randomBytes(bytes).toString('hex');

export const randomFingerprint = (): string => randomBytes(6).toString('hex');

export const randomKeyFile = (): string =>
  randomBytes(756).toString('base64').replace(/\s+/g, '');

/** 在目标文件同目录加排他锁 (`${targetFile}.lock`) */
export const withStateLock = <T>(
  targetFile: string,
  fn: () => T,
  locale?: CoddLocale,
): T =>
  wrapErr(() => dbWithFileLock(targetFile, fn, { toolName: 'codd', locale }));

/** 原子写入文件 (强制 LF、`wx` + `fsync` + `chmod` + 跨平台 rename, 默认 `0600`) */
export const writeSecretFile = (
  filePath: string,
  content: string,
  mode = 0o600,
  locale?: CoddLocale,
): void => wrapErr(() => dbWriteFileAtomic(filePath, content, mode, locale));

export const assertSafeStateDir = (
  dirPath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
  treatLeafAsAncestor = false,
): void =>
  wrapErr(() =>
    dbAssertSafeDir(dirPath, locale, platform, treatLeafAsAncestor),
  );

export const assertSafeStateFile = (
  filePath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void => wrapErr(() => dbAssertSafeFile(filePath, locale, platform));

export const joinRawUncollapsed = (
  base: string,
  rel: string,
  platform: NodeJS.Platform = process.platform,
): string => dbJoinRawUncollapsed(base, rel, platform);

export const removeDirBestEffort = (dir: string): void => {
  dbRemoveDirBestEffort(dir);
};

export const readManifestFileText = (
  manifestPath: string,
  locale?: CoddLocale,
): string =>
  wrapErr(() =>
    dbReadRegularTextFile(manifestPath, {
      locale,
      notFoundMessage: loc(
        locale,
        `找不到清单文件 ${manifestPath}, 请运行 codd wizard 打开交互式向导、执行 codd init 导出模板, 或通过 manifest 选项直接传入清单对象`,
        `Manifest file not found: ${manifestPath}. Run 'codd wizard' for the interactive wizard, 'codd init' to export templates, or pass a manifest object.`,
      ),
    }),
  );

/** 由清单绝对路径推导同目录无敏伴生锁 (`<dir>/<stem>.lock.json`) */
export const deriveCompanionLockPath = (
  manifestPath: string,
  platform: NodeJS.Platform = process.platform,
): string => dbDeriveCompanionLockPath(manifestPath, platform);

/** 推导 `--global-only` 全局锁文件路径 (`<stateDir>/instances/<fingerprint>.lock.json`) */
export const deriveGlobalOnlyLockPath = (
  stateDir: string,
  fingerprint: string,
  platform: NodeJS.Platform = process.platform,
): string => dbDeriveGlobalOnlyLockPath(stateDir, fingerprint, platform);

/** 只读加载并校验无敏伴生锁 (不存在返回 `null`; 损坏或含敏感字段抛 `ConfigError`) */
export const readInstanceLock = (
  lockPath: string,
  locale?: CoddLocale,
): InstanceLock | null =>
  wrapErr(() => {
    const raw = dbReadInstanceLock<CoddInstanceLockV2>(
      lockPath,
      'codd',
      locale,
    );
    return raw as InstanceLock | null;
  });

/** 原子写入无敏伴生锁 (`0644`, 写盘前经物理无敏红线断言) */
export const writeInstanceLock = (
  lockPath: string,
  lock: InstanceLock,
  opts?: { locale?: CoddLocale; forbiddenSecrets?: readonly string[] },
): void =>
  wrapErr(() =>
    dbWriteInstanceLock(lockPath, lock as CoddInstanceLockV2, opts),
  );

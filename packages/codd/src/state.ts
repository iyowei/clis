/**
 * 实例指纹与高熵凭证幂等状态机 (`.codd-state/`), 供 `generate.ts` 与 `emit-*.ts` 消费。
 * 职责: 排他文件锁 (`withStateLock`)、敏感文件原子写 (`writeSecretFile`, LF + `wx` + `fsync` + `0600` + 跨平台 rename)、
 * 状态目录初始化 (`0700` + 内建 `.gitignore` 防明文入库) 及旧状态校验与按 `rotate` 策略的凭证合并 (`loadOrUpdateState`)。
 */
import { randomBytes } from 'node:crypto';
import {
  chmodSync,
  closeSync,
  existsSync,
  fsyncSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { assertSafeStateDir, assertSafeStateFile } from './state-guard.ts';
import {
  ConfigError,
  type DeployManifest,
  type GenerateState,
  type RotateMode,
} from './types.ts';

const FINGERPRINT_RE = /^[a-z0-9-]{6,32}$/;
const STATE_ALNUM_RE = /^[A-Za-z0-9]+$/;
const STATE_KEYFILE_RE = /^[A-Za-z0-9+/=]{16,1024}$/;
const STATE_DB_RE = /^[A-Za-z0-9_-]{1,63}$/;
const RETRYABLE_RENAME_CODES = new Set(['EPERM', 'EACCES', 'EBUSY']);
const WIN32_RENAME_DELAYS_MS = [25, 75, 150, 300] as const;
const SLEEP_BUFFER = new Int32Array(new SharedArrayBuffer(4));

const sleepSync = (ms: number): void => {
  if (ms <= 0) return;
  Atomics.wait(SLEEP_BUFFER, 0, 0, ms);
};

export const randomAlnumSecret = (bytes = 12): string =>
  randomBytes(bytes).toString('hex');

export const randomFingerprint = (): string => randomBytes(6).toString('hex');

export const randomKeyFile = (): string =>
  randomBytes(756).toString('base64').replace(/\s+/g, '');

const renameAtomically = (tmpPath: string, targetPath: string): void => {
  const maxAttempts =
    process.platform === 'win32' ? WIN32_RENAME_DELAYS_MS.length + 1 : 1;
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    try {
      renameSync(tmpPath, targetPath);
      return;
    } catch (err) {
      const code =
        typeof err === 'object' && err !== null && 'code' in err
          ? String((err as { code?: unknown }).code)
          : '';
      const canRetry =
        process.platform === 'win32' &&
        RETRYABLE_RENAME_CODES.has(code) &&
        attempt < maxAttempts - 1;
      if (!canRetry) throw err;
      sleepSync(WIN32_RENAME_DELAYS_MS[attempt] ?? 100);
    }
  }
};

/**
 * 原子写入敏感文件 (强制 LF、同目录排他临时文件 wx + fsync + chmod + rename),
 * 防止写入中途异常截断既有生产凭证或遭同目录符号链接劫持。
 */
export const writeSecretFile = (
  filePath: string,
  content: string,
  mode = 0o600,
  locale?: CoddLocale,
): void => {
  assertSafeStateFile(filePath, locale);
  const normalized = content.replaceAll('\r\n', '\n');
  const dir = dirname(filePath);
  const tmpName = `.${basename(filePath)}.${process.pid}.${randomBytes(6).toString('hex')}.tmp`;
  const tmpPath = join(dir, tmpName);

  let fd: number | null = null;
  try {
    fd = openSync(tmpPath, 'wx', mode);
    writeFileSync(fd, normalized, 'utf8');
    fsyncSync(fd);
    closeSync(fd);
    fd = null;
    chmodSync(tmpPath, mode);
    renameAtomically(tmpPath, filePath);
  } catch (err) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure on error path
      }
    }
    rmSync(tmpPath, { force: true });
    throw err;
  }
};

const parseLockPid = (lockPath: string): number | null => {
  try {
    const raw = readFileSync(lockPath, 'utf8');
    const match = /^pid=(\d+)$/m.exec(raw);
    if (match === null) return null;
    const pid = Number(match[1]);
    return Number.isInteger(pid) && pid > 0 ? pid : null;
  } catch {
    return null;
  }
};

const isProcessAlive = (pid: number): boolean => {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    const code =
      typeof err === 'object' && err !== null && 'code' in err
        ? String((err as { code?: unknown }).code)
        : '';
    return code === 'EPERM';
  }
};

const lockConflictError = (
  lockPath: string,
  ownerHint: string,
  locale?: CoddLocale,
): ConfigError =>
  new ConfigError(
    loc(
      locale,
      `检测到并发写锁 ${lockPath}${ownerHint}, 可能有另一个 codd 进程正在运行 (若确认无并发进程, 请手动删除该锁文件后重试)`,
      `Concurrent write lock detected at ${lockPath}${ownerHint}; another codd process may be running (remove the lock file manually if stale and retry)`,
    ),
  );

const acquireLockFd = (lockPath: string, locale?: CoddLocale): number => {
  for (let attempt = 0; attempt < 2; attempt += 1) {
    try {
      return openSync(lockPath, 'wx', 0o600);
    } catch (err) {
      const code =
        typeof err === 'object' && err !== null && 'code' in err
          ? String((err as { code?: unknown }).code)
          : '';
      if (code !== 'EEXIST') throw err;
      const ownerPid = parseLockPid(lockPath);
      if (attempt === 0 && ownerPid !== null && !isProcessAlive(ownerPid)) {
        rmSync(lockPath, { force: true });
        continue;
      }
      const ownerHint = ownerPid !== null ? ` (pid=${String(ownerPid)})` : '';
      throw lockConflictError(lockPath, ownerHint, locale);
    }
  }
  throw lockConflictError(lockPath, '', locale);
};

/**
 * 在状态文件同目录加排他锁 (${stateFile}.lock, wx 模式), 防止多进程并发改写状态与交付包。
 * 自动识别已退出进程的陈旧死锁并回收, 且在写锁元数据失败时清理锁文件防泄漏。
 */
export const withStateLock = <T>(
  stateFile: string,
  fn: () => T,
  locale?: CoddLocale,
): T => {
  const lockPath = `${stateFile}.lock`;
  const fd = acquireLockFd(lockPath, locale);

  try {
    writeFileSync(
      fd,
      `pid=${process.pid}\ncreatedAt=${new Date().toISOString()}\n`,
      'utf8',
    );
  } catch (err) {
    try {
      closeSync(fd);
    } catch {
      // ignore close failure on error path
    }
    rmSync(lockPath, { force: true });
    throw err;
  }
  closeSync(fd);

  try {
    return fn();
  } finally {
    rmSync(lockPath, { force: true });
  }
};

/**
 * 创建 .codd-state/ 状态目录并收紧 0700 权限, 同时自动写入内建 .gitignore (*),
 * 确保用户在任何外部业务 Git 仓库运行 codd 时都不会把明文凭证误提交入库。
 */
export const prepareStateDir = (
  stateDir: string,
  locale?: CoddLocale,
): void => {
  assertSafeStateDir(stateDir, locale);
  mkdirSync(stateDir, { recursive: true, mode: 0o700 });
  chmodSync(stateDir, 0o700);
  const gitignorePath = join(stateDir, '.gitignore');
  assertSafeStateFile(gitignorePath, locale);
  try {
    const fd = openSync(gitignorePath, 'wx', 0o600);
    try {
      writeFileSync(fd, '*\n', 'utf8');
    } finally {
      closeSync(fd);
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'EEXIST') throw err;
    assertSafeStateFile(gitignorePath, locale);
  }
};

const pickSecret = (
  explicitVal: string | undefined,
  prevVal: string | undefined,
  shouldRotate: boolean,
  generator: () => string,
): string => {
  if (explicitVal !== undefined) return explicitVal;
  if (!shouldRotate && prevVal) return prevVal;
  return generator();
};

const assertStateField = (
  ok: boolean,
  stateFile: string,
  field: string,
  locale?: CoddLocale,
): void => {
  if (!ok) {
    throw new ConfigError(
      loc(
        locale,
        `状态文件 ${stateFile} 字段 '${field}' 格式非法或已被篡改, 已拒绝加载`,
        `State file ${stateFile} field '${field}' is invalid or tampered; refused to load`,
      ),
    );
  }
};

const validatePreviousStateFields = (
  stateFile: string,
  raw: Record<string, unknown>,
  locale?: CoddLocale,
): Partial<GenerateState> => {
  if (raw.fingerprint !== undefined) {
    assertStateField(
      typeof raw.fingerprint === 'string' &&
        FINGERPRINT_RE.test(raw.fingerprint),
      stateFile,
      'fingerprint',
      locale,
    );
  }

  const alnumKeys = [
    'rootUsername',
    'rootPassword',
    'backupUsername',
    'backupPassword',
  ] as const;
  for (const key of alnumKeys) {
    const val = raw[key];
    if (val !== undefined) {
      assertStateField(
        typeof val === 'string' &&
          STATE_ALNUM_RE.test(val) &&
          val !== 'CHANGE_ME',
        stateFile,
        key,
        locale,
      );
    }
  }

  if (raw.keyFile !== undefined) {
    assertStateField(
      typeof raw.keyFile === 'string' && STATE_KEYFILE_RE.test(raw.keyFile),
      stateFile,
      'keyFile',
      locale,
    );
  }

  if (raw.appPasswords !== undefined) {
    const apps = raw.appPasswords;
    assertStateField(
      apps !== null && typeof apps === 'object' && !Array.isArray(apps),
      stateFile,
      'appPasswords',
      locale,
    );
    for (const [db, pwd] of Object.entries(apps as Record<string, unknown>)) {
      assertStateField(
        STATE_DB_RE.test(db) &&
          typeof pwd === 'string' &&
          STATE_ALNUM_RE.test(pwd) &&
          pwd !== 'CHANGE_ME',
        stateFile,
        `appPasswords.${db}`,
        locale,
      );
    }
  }

  return raw as Partial<GenerateState>;
};

const readPreviousState = (
  stateFile: string,
  locale?: CoddLocale,
): Partial<GenerateState> => {
  assertSafeStateFile(stateFile, locale);
  if (!existsSync(stateFile)) return {};
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(stateFile, 'utf8'));
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        locale,
        `状态文件 ${stateFile} 损坏 (不是合法 JSON): ${detail}`,
        `Corrupted state file ${stateFile} (invalid JSON): ${detail}`,
      ),
    );
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new ConfigError(
      loc(
        locale,
        `状态文件 ${stateFile} 损坏 (顶层应为 JSON 对象)`,
        `Corrupted state file ${stateFile} (top level must be a JSON object)`,
      ),
    );
  }
  return validatePreviousStateFields(
    stateFile,
    parsed as Record<string, unknown>,
    locale,
  );
};

/**
 * 读取并校验既有状态文件后, 按 `rotate` 与 `newFingerprint` 策略合并产出新 `GenerateState` (纯计算, 不直接写盘)。
 *
 * 合并优先级:
 * - `fingerprint`: `newFingerprint=true` 时重随机, 否则复用旧指纹 (首次则新建 12 位 hex);
 * - `rootPassword` / `keyFile`: 清单显式值 > (`rotate !== 'all'` 时的旧值) > 新随机生成;
 * - `backupPassword` / `appPasswords[db]`: 清单显式值 > (`rotate === 'none'` 时的旧值) > 新随机生成
 *   (仅保留当前 `manifest.apps` 内的库, 已删业务库不再带入)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  prev = { fingerprint: 'a1b2c3d4e5f6', rootPassword: 'R0', backupPassword: 'B0',
 *                  keyFile: 'K0...', appPasswords: { shop: 'S0', legacy: 'L0' } }
 *         manifest.apps = [{ db: 'shop', user: 'shopu' }], rotate = 'apps', newFingerprint = false
 * Step 1: readPreviousState 解析并校验旧状态字段格式 (损坏或篡改抛 ConfigError)
 * Step 2: rotate='apps' -> 保留 fingerprint / rootPassword / keyFile; 轮换 backupPassword 与 shop 密码; 丢弃 legacy
 * Output: GenerateState { fingerprint: 'a1b2c3d4e5f6', rootPassword: 'R0', backupPassword: '<新24位hex>',
 *                         keyFile: 'K0...', appPasswords: { shop: '<新24位hex>' }, updatedAt: '<ISO>' }
 * ```
 */
export const loadOrUpdateState = (
  stateFile: string,
  manifest: DeployManifest,
  rotate: RotateMode,
  newFingerprint: boolean,
  locale?: CoddLocale,
): GenerateState => {
  const prev = readPreviousState(stateFile, locale);

  const fingerprint = newFingerprint
    ? randomFingerprint()
    : prev.fingerprint || randomFingerprint();

  const rootUsername =
    manifest.auth?.rootUsername ?? prev.rootUsername ?? 'root';
  const backupUsername =
    manifest.auth?.backupUsername ?? prev.backupUsername ?? 'backup';

  const rotateAll = rotate === 'all';
  const rotateApps = rotate === 'apps' || rotate === 'all';

  const rootPassword = pickSecret(
    manifest.auth?.rootPassword,
    prev.rootPassword,
    rotateAll,
    () => randomAlnumSecret(12),
  );

  const backupPassword = pickSecret(
    manifest.auth?.backupPassword,
    prev.backupPassword,
    rotateApps,
    () => randomAlnumSecret(12),
  );

  const keyFile = pickSecret(
    manifest.auth?.keyFile?.trim() || undefined,
    prev.keyFile,
    rotateAll,
    randomKeyFile,
  );

  const appPasswords: Record<string, string> = {};
  for (const app of manifest.apps) {
    appPasswords[app.db] = pickSecret(
      app.password,
      prev.appPasswords?.[app.db],
      rotateApps,
      () => randomAlnumSecret(12),
    );
  }

  return {
    mode: manifest.mode,
    name: manifest.name,
    fingerprint,
    rootUsername,
    rootPassword,
    backupUsername,
    backupPassword,
    keyFile,
    appPasswords,
    updatedAt: new Date().toISOString(),
  };
};

/**
 * 本地伴生无敏锁 (`<stem>.lock.json`) 与 `--global-only` 锁 (`<stateDir>/instances/<fp>.lock.json`)。
 * 职责: 路径推导、固定键序序列化、物理无敏断言 (`assertNoSensitiveKeys`) 及业务账号增量 diff 计算。
 */
import { existsSync } from 'node:fs';
import { dirname, posix, win32 } from 'node:path';

import {
  assertSafeStateFile,
  ensureSafeDir,
  readRegularTextFile,
  writeFileAtomic,
} from './fs-guard.ts';
import { validateInstanceLockV2 } from './lock-validate.ts';
import { assertNoSensitiveKeys } from './sensitive-guard.ts';
import {
  DbStateError,
  type DbStateLocale,
  type DbToolId,
  dbLoc,
} from './types.ts';

export { validateInstanceLockV2 } from './lock-validate.ts';

export interface PodmanTargetSummary {
  kind: 'podman';
  nodeName: string;
  os: 'linux' | 'macos' | 'windows';
  sshTarget?: string;
  host: string;
  bindIp: string;
  networkMode: 'bridge' | 'host';
  port: number;
  hostPort: number;
  sentinelPort?: number;
  bundleDirName: string;
  stackDir: string;
  backupDir: string;
}

export interface K8sTargetSummary {
  kind: 'k8s';
  namespace: string;
  releaseName: string;
  secretName: string;
  usesExternalSecret: boolean;
  port: number;
  hostPort?: number;
  nodePort?: number;
  sentinelPort?: number;
  sentinelNodePort?: number;
}

export type TargetSummary = PodmanTargetSummary | K8sTargetSummary;

export interface BaseInstanceLockV2 {
  schemaVersion: 2;
  tool: DbToolId;
  mode: string;
  name: string;
  stackPrefix: string;
  fingerprint: string;
  targets: TargetSummary[];
  updatedAt: string;
}

export interface CoddProvisionedApp {
  db: string;
  user: string;
}

export interface CoddInstanceLockV2 extends BaseInstanceLockV2 {
  tool: 'codd';
  rootUsername: string;
  backupUsername: string;
  primaryAppDb: string;
  provisionedApps: CoddProvisionedApp[];
}

export interface ReddProvisionedApp {
  name: string;
  user: string;
  keyPrefix?: string;
  readOnly?: boolean;
  subscribeChannels?: string[];
}

export interface ReddInstanceLockV2 extends BaseInstanceLockV2 {
  tool: 'redd';
  persistence: 'memory-only' | 'rdb' | 'aof' | 'hybrid';
  adminUsername: string;
  backupUsername: string;
  probeUsername: string;
  replUsername: string;
  sentinelUsername: string;
  provisionedApps: ReddProvisionedApp[];
}

export type InstanceLockV2 = CoddInstanceLockV2 | ReddInstanceLockV2;

/** 由清单绝对路径推导同目录无敏伴生锁路径 (`<dir>/<stem>.lock.json`) */
export function deriveCompanionLockPath(
  manifestPath: string,
  platform: NodeJS.Platform = process.platform,
): string {
  const ops = platform === 'win32' ? win32 : posix;
  const dir = ops.dirname(manifestPath);
  const base = ops.basename(manifestPath);
  const stem = base.toLowerCase().endsWith('.json') ? base.slice(0, -5) : base;
  return ops.join(dir, `${stem}.lock.json`);
}

/** 推导 `--global-only` 模式的全局锁文件路径 (`<stateDir>/instances/<fingerprint>.lock.json`) */
export function deriveGlobalOnlyLockPath(
  stateDir: string,
  fingerprint: string,
  platform: NodeJS.Platform = process.platform,
): string {
  const ops = platform === 'win32' ? win32 : posix;
  return ops.join(stateDir, 'instances', `${fingerprint}.lock.json`);
}

/** 固定键序格式化伴生锁 JSON (稳定 Git diff, 格式化前强制无敏红线断言) */
export function canonicalizeLockJson(
  lock: InstanceLockV2,
  opts: { locale?: DbStateLocale; forbiddenSecrets?: readonly string[] } = {},
): string {
  assertNoSensitiveKeys(lock, '<lock.json>', {
    locale: opts.locale,
    extraForbiddenValues: opts.forbiddenSecrets,
  });
  return `${JSON.stringify(lock, null, 2)}\n`;
}

/** 读取并校验伴生锁文件 (不存在返回 null; 损坏或含敏感字段抛 DbStateError) */
export function readInstanceLock<T extends InstanceLockV2>(
  lockPath: string,
  expectedTool: T['tool'],
  locale?: DbStateLocale,
): T | null {
  assertSafeStateFile(lockPath, locale);
  if (!existsSync(lockPath)) return null;
  const text = readRegularTextFile(lockPath, { locale });
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new DbStateError(
      dbLoc(
        locale,
        `伴生锁文件 ${lockPath} 损坏 (不是合法 JSON): ${detail}`,
        `Corrupted lock file ${lockPath} (invalid JSON): ${detail}`,
      ),
    );
  }
  return validateInstanceLockV2(parsed, expectedTool, lockPath, locale) as T;
}

/** 原子写入无敏伴生锁 (`0644` LF, 写入前经过物理无敏红线断言) */
export function writeInstanceLock(
  lockPath: string,
  lock: InstanceLockV2,
  opts: { locale?: DbStateLocale; forbiddenSecrets?: readonly string[] } = {},
): void {
  const validated = validateInstanceLockV2(
    lock,
    lock.tool,
    lockPath,
    opts.locale,
  );
  const serialized = canonicalizeLockJson(validated, opts);
  ensureSafeDir(dirname(lockPath), 0o755, opts.locale, true);
  writeFileAtomic(lockPath, serialized, 0o644, opts.locale);
}

export interface CoddAppDiff {
  added: CoddProvisionedApp[];
  removed: CoddProvisionedApp[];
  userChanged: Array<{ db: string; prevUser: string; nextUser: string }>;
  unchanged: CoddProvisionedApp[];
  primaryMissing: boolean;
}

/** 计算 `codd` 清单业务库相对伴生锁的增量/删除/用户名变更 */
export function diffCoddApps(
  prevLock: CoddInstanceLockV2 | null,
  nextApps: readonly CoddProvisionedApp[],
): CoddAppDiff {
  if (prevLock === null) {
    return {
      added: nextApps.map((a) => ({ db: a.db, user: a.user })),
      removed: [],
      userChanged: [],
      unchanged: [],
      primaryMissing: false,
    };
  }
  const prevByDb = new Map(prevLock.provisionedApps.map((a) => [a.db, a]));
  const nextByDb = new Map(nextApps.map((a) => [a.db, a]));
  const added: CoddProvisionedApp[] = [];
  const removed: CoddProvisionedApp[] = [];
  const userChanged: Array<{ db: string; prevUser: string; nextUser: string }> =
    [];
  const unchanged: CoddProvisionedApp[] = [];

  for (const app of nextApps) {
    const prev = prevByDb.get(app.db);
    if (prev === undefined) {
      added.push({ db: app.db, user: app.user });
    } else if (prev.user !== app.user) {
      userChanged.push({ db: app.db, prevUser: prev.user, nextUser: app.user });
    } else {
      unchanged.push({ db: app.db, user: app.user });
    }
  }
  for (const prev of prevLock.provisionedApps) {
    if (!nextByDb.has(prev.db)) {
      removed.push({ db: prev.db, user: prev.user });
    }
  }
  return {
    added,
    removed,
    userChanged,
    unchanged,
    primaryMissing: !nextByDb.has(prevLock.primaryAppDb),
  };
}

export interface ReddAppDiff {
  added: ReddProvisionedApp[];
  removed: ReddProvisionedApp[];
  aclChanged: Array<{
    name: string;
    prev: ReddProvisionedApp;
    next: ReddProvisionedApp;
  }>;
  unchanged: ReddProvisionedApp[];
}

const normPrefix = (p: string | undefined): string =>
  (p ?? '').replace(/\*+$/, '');

const normSubscribeChannels = (
  channels: readonly string[] | undefined,
): string =>
  channels && channels.length > 0
    ? [...new Set(channels)].sort().join('\0')
    : '';

/** 计算 `redd` 清单业务 ACL 账号相对伴生锁的新增/删除/规则变更 */
export function diffReddApps(
  prevLock: ReddInstanceLockV2 | null,
  nextApps: readonly ReddProvisionedApp[],
): ReddAppDiff {
  if (prevLock === null) {
    return {
      added: [...nextApps],
      removed: [],
      aclChanged: [],
      unchanged: [],
    };
  }
  const prevByName = new Map(prevLock.provisionedApps.map((a) => [a.name, a]));
  const nextByName = new Map(nextApps.map((a) => [a.name, a]));
  const added: ReddProvisionedApp[] = [];
  const removed: ReddProvisionedApp[] = [];
  const aclChanged: ReddAppDiff['aclChanged'] = [];
  const unchanged: ReddProvisionedApp[] = [];

  for (const app of nextApps) {
    const prev = prevByName.get(app.name);
    if (prev === undefined) {
      added.push(app);
      continue;
    }
    const changed =
      prev.user !== app.user ||
      normPrefix(prev.keyPrefix) !== normPrefix(app.keyPrefix) ||
      Boolean(prev.readOnly) !== Boolean(app.readOnly) ||
      normSubscribeChannels(prev.subscribeChannels) !==
        normSubscribeChannels(app.subscribeChannels);
    if (changed) aclChanged.push({ name: app.name, prev, next: app });
    else unchanged.push(app);
  }
  for (const prev of prevLock.provisionedApps) {
    if (!nextByName.has(prev.name)) removed.push(prev);
  }
  return { added, removed, aclChanged, unchanged };
}

/**
 * Schema v2 伴生锁字段级严格校验器 (供 `lock-file.ts` 内部复用)。
 */
import { isSafeDisplayString } from './display-sanitize.ts';
import type {
  BaseInstanceLockV2,
  CoddInstanceLockV2,
  CoddProvisionedApp,
  InstanceLockV2,
  K8sTargetSummary,
  PodmanTargetSummary,
  ReddInstanceLockV2,
  ReddProvisionedApp,
  TargetSummary,
} from './lock-file.ts';
import { assertNoSensitiveKeys } from './sensitive-guard.ts';
import {
  DbStateError,
  type DbStateLocale,
  type DbToolId,
  dbLoc,
} from './types.ts';

const FINGERPRINT_RE = /^[a-z0-9-]{6,32}$/;
const ACL_SUBSCRIBE_CHANNEL_RE = /^[A-Za-z0-9._:/-]{1,128}$/;
const MAX_SUBSCRIBE_CHANNELS = 32;
const VALID_OS = new Set(['linux', 'macos', 'windows']);
const VALID_NET_MODE = new Set(['bridge', 'host']);
const VALID_PERSISTENCE = new Set(['memory-only', 'rdb', 'aof', 'hybrid']);
const MAX_LOCK_TARGETS = 32;
const MAX_PROVISIONED_APPS = 128;
const MAX_LOCK_STRING_LEN = 512;

const isPlainObj = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v);

const isNonEmptyStr = (v: unknown): v is string =>
  isSafeDisplayString(v, MAX_LOCK_STRING_LEN);

const isSafeOptionalStr = (v: unknown): v is string =>
  v === '' || isSafeDisplayString(v, MAX_LOCK_STRING_LEN);

const isPortInt = (v: unknown): v is number =>
  typeof v === 'number' && Number.isInteger(v) && v >= 1 && v <= 65535;

function failField(
  filePath: string,
  field: string,
  locale?: DbStateLocale,
): never {
  throw new DbStateError(
    dbLoc(
      locale,
      `伴生锁文件 ${filePath} 字段 '${field}' 非法或已损坏, 已拒绝加载`,
      `Lock file ${filePath} field '${field}' is invalid or corrupted; refused to load`,
    ),
  );
}

const assertField = (
  cond: boolean,
  filePath: string,
  field: string,
  locale?: DbStateLocale,
): void => {
  if (!cond) failField(filePath, field, locale);
};

const validatePodmanTarget = (
  item: Record<string, unknown>,
  p: string,
  filePath: string,
  locale?: DbStateLocale,
): PodmanTargetSummary => {
  assertField(isNonEmptyStr(item.nodeName), filePath, `${p}.nodeName`, locale);
  assertField(
    typeof item.os === 'string' && VALID_OS.has(item.os),
    filePath,
    `${p}.os`,
    locale,
  );
  if (item.sshTarget !== undefined) {
    assertField(
      isSafeOptionalStr(item.sshTarget),
      filePath,
      `${p}.sshTarget`,
      locale,
    );
  }
  assertField(isNonEmptyStr(item.host), filePath, `${p}.host`, locale);
  assertField(isNonEmptyStr(item.bindIp), filePath, `${p}.bindIp`, locale);
  assertField(
    typeof item.networkMode === 'string' &&
      VALID_NET_MODE.has(item.networkMode),
    filePath,
    `${p}.networkMode`,
    locale,
  );
  assertField(isPortInt(item.port), filePath, `${p}.port`, locale);
  assertField(isPortInt(item.hostPort), filePath, `${p}.hostPort`, locale);
  if (item.sentinelPort !== undefined) {
    assertField(
      isPortInt(item.sentinelPort),
      filePath,
      `${p}.sentinelPort`,
      locale,
    );
  }
  assertField(
    isNonEmptyStr(item.bundleDirName),
    filePath,
    `${p}.bundleDirName`,
    locale,
  );
  assertField(isNonEmptyStr(item.stackDir), filePath, `${p}.stackDir`, locale);
  assertField(
    isNonEmptyStr(item.backupDir),
    filePath,
    `${p}.backupDir`,
    locale,
  );
  const out: PodmanTargetSummary = {
    kind: 'podman',
    nodeName: item.nodeName as string,
    os: item.os as PodmanTargetSummary['os'],
    host: item.host as string,
    bindIp: item.bindIp as string,
    networkMode: item.networkMode as PodmanTargetSummary['networkMode'],
    port: item.port as number,
    hostPort: item.hostPort as number,
    bundleDirName: item.bundleDirName as string,
    stackDir: item.stackDir as string,
    backupDir: item.backupDir as string,
  };
  if (item.sshTarget !== undefined && (item.sshTarget as string) !== '') {
    out.sshTarget = item.sshTarget as string;
  }
  if (item.sentinelPort !== undefined) {
    out.sentinelPort = item.sentinelPort as number;
  }
  return out;
};

const validateK8sTarget = (
  item: Record<string, unknown>,
  p: string,
  filePath: string,
  locale?: DbStateLocale,
): K8sTargetSummary => {
  assertField(
    isNonEmptyStr(item.namespace),
    filePath,
    `${p}.namespace`,
    locale,
  );
  assertField(
    isNonEmptyStr(item.releaseName),
    filePath,
    `${p}.releaseName`,
    locale,
  );
  assertField(
    isNonEmptyStr(item.secretName),
    filePath,
    `${p}.secretName`,
    locale,
  );
  assertField(
    typeof item.usesExternalSecret === 'boolean',
    filePath,
    `${p}.usesExternalSecret`,
    locale,
  );
  assertField(isPortInt(item.port), filePath, `${p}.port`, locale);
  for (const optPort of [
    'hostPort',
    'nodePort',
    'sentinelPort',
    'sentinelNodePort',
  ] as const) {
    if (item[optPort] !== undefined) {
      assertField(
        isPortInt(item[optPort]),
        filePath,
        `${p}.${optPort}`,
        locale,
      );
    }
  }
  const out: K8sTargetSummary = {
    kind: 'k8s',
    namespace: item.namespace as string,
    releaseName: item.releaseName as string,
    secretName: item.secretName as string,
    usesExternalSecret: item.usesExternalSecret as boolean,
    port: item.port as number,
  };
  if (item.hostPort !== undefined) out.hostPort = item.hostPort as number;
  if (item.nodePort !== undefined) out.nodePort = item.nodePort as number;
  if (item.sentinelPort !== undefined) {
    out.sentinelPort = item.sentinelPort as number;
  }
  if (item.sentinelNodePort !== undefined) {
    out.sentinelNodePort = item.sentinelNodePort as number;
  }
  return out;
};

const validateTarget = (
  item: unknown,
  idx: number,
  filePath: string,
  locale?: DbStateLocale,
): TargetSummary => {
  const p = `targets[${idx}]`;
  if (!isPlainObj(item)) failField(filePath, p, locale);
  if (item.kind === 'podman') {
    return validatePodmanTarget(item, p, filePath, locale);
  }
  if (item.kind === 'k8s') return validateK8sTarget(item, p, filePath, locale);
  return failField(filePath, `${p}.kind`, locale);
};

const validateCoddSpecific = (
  raw: Record<string, unknown>,
  base: BaseInstanceLockV2,
  filePath: string,
  locale?: DbStateLocale,
): CoddInstanceLockV2 => {
  assertField(
    isNonEmptyStr(raw.rootUsername),
    filePath,
    'rootUsername',
    locale,
  );
  assertField(
    isNonEmptyStr(raw.backupUsername),
    filePath,
    'backupUsername',
    locale,
  );
  assertField(
    isNonEmptyStr(raw.primaryAppDb),
    filePath,
    'primaryAppDb',
    locale,
  );
  assertField(
    Array.isArray(raw.provisionedApps) &&
      raw.provisionedApps.length <= MAX_PROVISIONED_APPS,
    filePath,
    'provisionedApps',
    locale,
  );
  const apps: CoddProvisionedApp[] = [];
  for (let i = 0; i < (raw.provisionedApps as unknown[]).length; i += 1) {
    const entry = (raw.provisionedApps as unknown[])[i];
    if (!isPlainObj(entry))
      failField(filePath, `provisionedApps[${i}]`, locale);
    assertField(
      isNonEmptyStr(entry.db),
      filePath,
      `provisionedApps[${i}].db`,
      locale,
    );
    assertField(
      isNonEmptyStr(entry.user),
      filePath,
      `provisionedApps[${i}].user`,
      locale,
    );
    apps.push({ db: entry.db as string, user: entry.user as string });
  }
  return {
    ...base,
    tool: 'codd',
    rootUsername: raw.rootUsername as string,
    backupUsername: raw.backupUsername as string,
    primaryAppDb: raw.primaryAppDb as string,
    provisionedApps: apps,
  };
};

const validateReddSpecific = (
  raw: Record<string, unknown>,
  base: BaseInstanceLockV2,
  filePath: string,
  locale?: DbStateLocale,
): ReddInstanceLockV2 => {
  assertField(
    typeof raw.persistence === 'string' &&
      VALID_PERSISTENCE.has(raw.persistence),
    filePath,
    'persistence',
    locale,
  );
  const seenSystemUsers = new Set<string>();
  for (const key of [
    'adminUsername',
    'backupUsername',
    'probeUsername',
    'replUsername',
    'sentinelUsername',
  ] as const) {
    const val = raw[key];
    assertField(
      isNonEmptyStr(val) &&
        val !== 'default' &&
        val !== 'CHANGE_ME' &&
        !seenSystemUsers.has(val),
      filePath,
      key,
      locale,
    );
    seenSystemUsers.add(val as string);
  }
  assertField(
    Array.isArray(raw.provisionedApps) &&
      raw.provisionedApps.length <= MAX_PROVISIONED_APPS,
    filePath,
    'provisionedApps',
    locale,
  );
  const apps: ReddProvisionedApp[] = [];
  for (let i = 0; i < (raw.provisionedApps as unknown[]).length; i += 1) {
    const entry = (raw.provisionedApps as unknown[])[i];
    if (!isPlainObj(entry))
      failField(filePath, `provisionedApps[${i}]`, locale);
    assertField(
      isNonEmptyStr(entry.name),
      filePath,
      `provisionedApps[${i}].name`,
      locale,
    );
    assertField(
      isNonEmptyStr(entry.user),
      filePath,
      `provisionedApps[${i}].user`,
      locale,
    );
    if (entry.keyPrefix !== undefined) {
      assertField(
        isSafeOptionalStr(entry.keyPrefix),
        filePath,
        `provisionedApps[${i}].keyPrefix`,
        locale,
      );
    }
    if (entry.readOnly !== undefined) {
      assertField(
        typeof entry.readOnly === 'boolean',
        filePath,
        `provisionedApps[${i}].readOnly`,
        locale,
      );
    }
    let validatedChannels: string[] | undefined;
    if (entry.subscribeChannels !== undefined) {
      assertField(
        Array.isArray(entry.subscribeChannels) &&
          entry.subscribeChannels.length <= MAX_SUBSCRIBE_CHANNELS,
        filePath,
        `provisionedApps[${i}].subscribeChannels`,
        locale,
      );
      const seenChannels = new Set<string>();
      const list: string[] = [];
      for (
        let j = 0;
        j < (entry.subscribeChannels as unknown[]).length;
        j += 1
      ) {
        const ch = (entry.subscribeChannels as unknown[])[j];
        assertField(
          typeof ch === 'string' &&
            ACL_SUBSCRIBE_CHANNEL_RE.test(ch) &&
            !ch.startsWith('__sentinel__:') &&
            !seenChannels.has(ch),
          filePath,
          `provisionedApps[${i}].subscribeChannels[${j}]`,
          locale,
        );
        seenChannels.add(ch as string);
        list.push(ch as string);
      }
      if (list.length > 0) validatedChannels = list;
    }
    const item: ReddProvisionedApp = {
      name: entry.name as string,
      user: entry.user as string,
    };
    if (entry.keyPrefix !== undefined && (entry.keyPrefix as string) !== '') {
      item.keyPrefix = entry.keyPrefix as string;
    }
    if (entry.readOnly === true) item.readOnly = true;
    if (validatedChannels !== undefined) {
      item.subscribeChannels = validatedChannels;
    }
    apps.push(item);
  }
  return {
    ...base,
    tool: 'redd',
    persistence: raw.persistence as ReddInstanceLockV2['persistence'],
    adminUsername: raw.adminUsername as string,
    backupUsername: raw.backupUsername as string,
    probeUsername: raw.probeUsername as string,
    replUsername: raw.replUsername as string,
    sentinelUsername: raw.sentinelUsername as string,
    provisionedApps: apps,
  };
};

/** 严格校验 Schema v2 伴生锁对象并强制零敏感键断言 */
export function validateInstanceLockV2(
  raw: unknown,
  expectedTool: DbToolId,
  filePath: string,
  locale?: DbStateLocale,
): InstanceLockV2 {
  if (!isPlainObj(raw)) failField(filePath, '<root>', locale);
  assertNoSensitiveKeys(raw, filePath, { locale });
  assertField(raw.schemaVersion === 2, filePath, 'schemaVersion', locale);
  assertField(raw.tool === expectedTool, filePath, 'tool', locale);
  assertField(isNonEmptyStr(raw.mode), filePath, 'mode', locale);
  assertField(isNonEmptyStr(raw.name), filePath, 'name', locale);
  assertField(isNonEmptyStr(raw.stackPrefix), filePath, 'stackPrefix', locale);
  assertField(
    typeof raw.fingerprint === 'string' && FINGERPRINT_RE.test(raw.fingerprint),
    filePath,
    'fingerprint',
    locale,
  );
  assertField(
    Array.isArray(raw.targets) && raw.targets.length <= MAX_LOCK_TARGETS,
    filePath,
    'targets',
    locale,
  );
  assertField(isNonEmptyStr(raw.updatedAt), filePath, 'updatedAt', locale);

  const targets = (raw.targets as unknown[]).map((t, i) =>
    validateTarget(t, i, filePath, locale),
  );
  const base: BaseInstanceLockV2 = {
    schemaVersion: 2,
    tool: expectedTool,
    mode: raw.mode as string,
    name: raw.name as string,
    stackPrefix: raw.stackPrefix as string,
    fingerprint: raw.fingerprint as string,
    targets,
    updatedAt: raw.updatedAt as string,
  };
  return expectedTool === 'codd'
    ? validateCoddSpecific(raw, base, filePath, locale)
    : validateReddSpecific(raw, base, filePath, locale);
}

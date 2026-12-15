/**
 * 清单子段内部校验器 (由 `validate.ts` 委托调用, 不进入公开 `.d.ts`):
 * 负责 `hardware`、标量字段、`apps`/`auth` ACL 互不冲突与 Kubernetes (`k8s`) 子段校验。
 */
import { HARDWARE_BOUNDS } from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import { type AppInput, ConfigError, type DeployManifest } from './types.ts';
import {
  VALID_EVICTION_POLICIES,
  VALID_PERSISTENCE,
  VALID_WORKLOADS,
  checkAllowedKeys,
  checkAlnum,
  checkDnsLabel,
  checkFiniteRange,
  checkIntRange,
  checkK8sResourceName,
  checkPattern,
  isPlainObject,
} from './validate-primitives.ts';

export interface SectionValidators {
  dnsLabelRe: RegExp;
  dnsSubdomainRe: RegExp;
  alnumRe: RegExp;
  aclUserRe: RegExp;
  validateAppInput: (
    app: Partial<AppInput>,
    locale?: ReddLocale,
  ) => string | null;
  warnings?: string[];
}

const ALLOWED_HARDWARE_KEYS = new Set([
  'cpuCores',
  'memoryGb',
  'diskGb',
  'workload',
  'expectedAppConnections',
]);
const ALLOWED_K8S_KEYS = new Set([
  'namespace',
  'releaseName',
  'storageClass',
  'serviceType',
  'nodePort',
  'sentinelNodePort',
  'podAntiAffinity',
  'existingSecret',
  'enableNetworkPolicy',
]);
const ALLOWED_APP_KEYS = new Set([
  'name',
  'user',
  'password',
  'keyPrefix',
  'readOnly',
  'subscribeChannels',
]);
const ALLOWED_AUTH_KEYS = new Set([
  'adminUsername',
  'adminPassword',
  'backupUsername',
  'backupPassword',
  'probeUsername',
  'probePassword',
  'replUsername',
  'replPassword',
  'sentinelUsername',
  'sentinelPassword',
  'existingSecret',
]);

const IMAGE_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._/:-]{0,254}$/;
const IMAGE_TAG_RE =
  /^(?:[A-Za-z0-9_][A-Za-z0-9._-]{0,127}(?:@sha256:[0-9a-f]{64})?|@?sha256:[0-9a-f]{64})$/;
const TZ_RE = /^[A-Za-z0-9_+-]+(?:\/[A-Za-z0-9_+-]+){0,2}$/;
const MASTER_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$/;

/** 校验可选 `hardware` 子段 */
export const validateHardwareSection = (
  hardware: unknown,
  locale?: ReddLocale,
): void => {
  if (hardware === undefined) return;
  if (!isPlainObject(hardware)) {
    throw new ConfigError(
      loc(
        locale,
        'hardware 必须是 JSON 对象',
        'hardware must be a JSON object',
      ),
    );
  }
  checkAllowedKeys(hardware, ALLOWED_HARDWARE_KEYS, 'hardware', locale);
  const { cpuCores: cpuB, memoryGb: memB, diskGb: diskB } = HARDWARE_BOUNDS;
  checkFiniteRange(
    hardware.cpuCores,
    cpuB.min,
    cpuB.max,
    'hardware.cpuCores',
    locale,
  );
  checkFiniteRange(
    hardware.memoryGb,
    memB.min,
    memB.max,
    'hardware.memoryGb',
    locale,
  );
  checkFiniteRange(
    hardware.diskGb,
    diskB.min,
    diskB.max,
    'hardware.diskGb',
    locale,
  );
  if (
    hardware.workload !== undefined &&
    (typeof hardware.workload !== 'string' ||
      !VALID_WORKLOADS.has(hardware.workload))
  ) {
    throw new ConfigError(
      loc(
        locale,
        `hardware.workload 只允许 cache、balanced、write-heavy 或 read-heavy, 当前为 '${String(hardware.workload)}'`,
        `hardware.workload only allows cache, balanced, write-heavy, or read-heavy (got '${String(hardware.workload)}')`,
      ),
    );
  }
  if (
    hardware.expectedAppConnections !== undefined &&
    (typeof hardware.expectedAppConnections !== 'number' ||
      !Number.isSafeInteger(hardware.expectedAppConnections) ||
      hardware.expectedAppConnections < 1)
  ) {
    throw new ConfigError(
      loc(
        locale,
        `hardware.expectedAppConnections 须为 1-${Number.MAX_SAFE_INTEGER} 之间的安全整数, 当前为 ${String(hardware.expectedAppConnections)}`,
        `hardware.expectedAppConnections must be a safe integer between 1 and ${Number.MAX_SAFE_INTEGER} (got ${String(hardware.expectedAppConnections)})`,
      ),
    );
  }
};

/** 校验清单标量字段 */
export const validateScalarFields = (
  m: DeployManifest,
  locale?: ReddLocale,
): void => {
  if (
    m.persistence !== undefined &&
    (typeof m.persistence !== 'string' || !VALID_PERSISTENCE.has(m.persistence))
  ) {
    throw new ConfigError(
      loc(
        locale,
        `persistence 只允许 memory-only、rdb、aof 或 hybrid, 当前为 '${String(m.persistence)}'`,
        `persistence only allows memory-only, rdb, aof, or hybrid (got '${String(m.persistence)}')`,
      ),
    );
  }
  if (
    m.maxmemoryPolicy !== undefined &&
    (typeof m.maxmemoryPolicy !== 'string' ||
      !VALID_EVICTION_POLICIES.has(m.maxmemoryPolicy))
  ) {
    throw new ConfigError(
      loc(
        locale,
        `不支持的 maxmemoryPolicy: '${String(m.maxmemoryPolicy)}'`,
        `Unsupported maxmemoryPolicy: '${String(m.maxmemoryPolicy)}'`,
      ),
    );
  }
  if (m.databases !== undefined) {
    checkIntRange(m.databases, 1, 128, 'databases', locale);
  }
  if (m.imageName !== undefined) {
    checkPattern(m.imageName, IMAGE_NAME_RE, 'imageName', {
      forbidDotDot: true,
      locale,
    });
  }
  if (m.imageTag !== undefined) {
    checkPattern(m.imageTag, IMAGE_TAG_RE, 'imageTag', { locale });
  }
  if (m.tz !== undefined) checkPattern(m.tz, TZ_RE, 'tz', { locale });
  if (m.masterName !== undefined) {
    checkPattern(m.masterName, MASTER_NAME_RE, 'masterName', { locale });
  }
  for (const [k, min] of [
    ['keepDaily', 1],
    ['keepWeekly', 0],
    ['backupMinFreeMb', 0],
    ['backupMaxTotalMb', 0],
  ] as const) {
    if (m[k] !== undefined) {
      checkIntRange(m[k], min, Number.MAX_SAFE_INTEGER, k, locale);
    }
  }
  if (m.multiNetAlias !== undefined && typeof m.multiNetAlias !== 'boolean') {
    throw new ConfigError(
      loc(
        locale,
        'multiNetAlias 必须为布尔值 (true 或 false)',
        'multiNetAlias must be a boolean (true or false)',
      ),
    );
  }
};

const collectSystemUsernames = (
  auth: DeployManifest['auth'],
  validators: SectionValidators,
  locale?: ReddLocale,
): Set<string> => {
  const defaults = {
    adminUsername: auth?.adminUsername ?? 'admin',
    backupUsername: auth?.backupUsername ?? 'backup',
    probeUsername: auth?.probeUsername ?? 'probe',
    replUsername: auth?.replUsername ?? 'repl',
    sentinelUsername: auth?.sentinelUsername ?? 'sentinel',
  };
  const used = new Set<string>();
  for (const [key, username] of Object.entries(defaults)) {
    if (
      typeof username !== 'string' ||
      !validators.aclUserRe.test(username) ||
      username === 'CHANGE_ME' ||
      username === 'default'
    ) {
      throw new ConfigError(
        loc(
          locale,
          `auth.${key} 非法 (仅允许 1-63 位字母/数字/_/-, 且不能为 default 或 CHANGE_ME)`,
          `auth.${key} is invalid (1-63 chars: letters, digits, '_', '-'; cannot be 'default' or CHANGE_ME)`,
        ),
      );
    }
    if (used.has(username)) {
      throw new ConfigError(
        loc(
          locale,
          `系统 ACL 账号名冲突: '${username}' 被多个系统角色复用`,
          `System ACL username collision: '${username}' is reused across multiple system roles`,
        ),
      );
    }
    used.add(username);
  }
  return used;
};

/** 校验 `apps` 与 `auth` 账号合法性与全局唯一性 */
export const validateAppsAndAuth = (
  apps: AppInput[],
  auth: DeployManifest['auth'],
  validators: SectionValidators,
  locale?: ReddLocale,
): void => {
  if (auth !== undefined) {
    if (!isPlainObject(auth)) {
      throw new ConfigError(
        loc(locale, 'auth 必须是 JSON 对象', 'auth must be a JSON object'),
      );
    }
    checkAllowedKeys(auth, ALLOWED_AUTH_KEYS, 'auth', locale);
    const pwdKeys = [
      'adminPassword',
      'backupPassword',
      'probePassword',
      'replPassword',
      'sentinelPassword',
    ] as const;
    for (const key of pwdKeys) {
      if (auth[key] !== undefined) {
        checkAlnum(auth[key], `auth.${key}`, validators.alnumRe, locale);
      }
    }
    if (auth.existingSecret !== undefined) {
      checkK8sResourceName(
        auth.existingSecret,
        'auth.existingSecret',
        validators.dnsSubdomainRe,
        locale,
      );
    }
  }

  const systemUsers = collectSystemUsernames(auth, validators, locale);

  if (!Array.isArray(apps) || apps.length === 0) {
    throw new ConfigError(
      loc(
        locale,
        'apps 至少需要配置 1 个业务 ACL 账号',
        'apps must define at least 1 application ACL account',
      ),
    );
  }

  const seenNames = new Set<string>();
  const seenUsers = new Set<string>(systemUsers);
  for (let i = 0; i < apps.length; i += 1) {
    const app = apps[i];
    if (!isPlainObject(app)) {
      throw new ConfigError(
        loc(
          locale,
          `apps[${i}] 必须是 JSON 对象`,
          `apps[${i}] must be a JSON object`,
        ),
      );
    }
    checkAllowedKeys(app, ALLOWED_APP_KEYS, `apps[${i}]`, locale);
    const appErr = validators.validateAppInput(
      app as Partial<AppInput>,
      locale,
    );
    if (appErr) throw new ConfigError(appErr);

    const typed = app as unknown as AppInput;
    if (seenNames.has(typed.name)) {
      throw new ConfigError(
        loc(
          locale,
          `apps 中存在重复角色名: ${typed.name}`,
          `Duplicate app name in apps: ${typed.name}`,
        ),
      );
    }
    seenNames.add(typed.name);

    if (seenUsers.has(typed.user)) {
      throw new ConfigError(
        loc(
          locale,
          `apps[${i}].user '${typed.user}' 与其他业务或系统 ACL 账号冲突`,
          `apps[${i}].user '${typed.user}' collides with another application or system ACL user`,
        ),
      );
    }
    seenUsers.add(typed.user);
  }
};

/** 校验 `k8s` 子段字段白名单、命名规则、`nodePort` 与网络策略开关 */
export const validateK8sSection = (
  k8s: DeployManifest['k8s'],
  isSentinelMode: boolean,
  validators: SectionValidators,
  locale?: ReddLocale,
): void => {
  if (k8s === undefined) return;
  if (!isPlainObject(k8s)) {
    throw new ConfigError(
      loc(locale, 'k8s 必须是 JSON 对象', 'k8s must be a JSON object'),
    );
  }
  checkAllowedKeys(k8s, ALLOWED_K8S_KEYS, 'k8s', locale);

  if (k8s.namespace !== undefined) {
    checkDnsLabel(
      k8s.namespace,
      'k8s.namespace',
      63,
      validators.dnsLabelRe,
      locale,
    );
  }
  if (k8s.releaseName !== undefined) {
    checkDnsLabel(
      k8s.releaseName,
      'k8s.releaseName',
      43,
      validators.dnsLabelRe,
      locale,
    );
  }
  if (k8s.storageClass !== undefined) {
    checkK8sResourceName(
      k8s.storageClass,
      'k8s.storageClass',
      validators.dnsSubdomainRe,
      locale,
    );
  }
  if (
    k8s.serviceType !== undefined &&
    k8s.serviceType !== 'ClusterIP' &&
    k8s.serviceType !== 'NodePort'
  ) {
    throw new ConfigError(
      loc(
        locale,
        `k8s.serviceType 只允许 ClusterIP 或 NodePort, 当前为 '${String(k8s.serviceType)}'`,
        `k8s.serviceType only allows ClusterIP or NodePort (got '${String(k8s.serviceType)}')`,
      ),
    );
  }
  if (k8s.nodePort !== undefined) {
    checkIntRange(k8s.nodePort, 30000, 32767, 'k8s.nodePort', locale);
  }
  if (k8s.sentinelNodePort !== undefined) {
    checkIntRange(
      k8s.sentinelNodePort,
      30000,
      32767,
      'k8s.sentinelNodePort',
      locale,
    );
  }
  if (
    isSentinelMode &&
    k8s.serviceType === 'NodePort' &&
    (k8s.nodePort ?? 30479) === (k8s.sentinelNodePort ?? 30579)
  ) {
    throw new ConfigError(
      loc(
        locale,
        'k8s.nodePort 与 k8s.sentinelNodePort 不能相同',
        'k8s.nodePort and k8s.sentinelNodePort must be distinct',
      ),
    );
  }
  if (
    k8s.podAntiAffinity !== undefined &&
    k8s.podAntiAffinity !== 'hard' &&
    k8s.podAntiAffinity !== 'soft'
  ) {
    throw new ConfigError(
      loc(
        locale,
        `k8s.podAntiAffinity 只允许 hard 或 soft, 当前为 '${String(k8s.podAntiAffinity)}'`,
        `k8s.podAntiAffinity only allows hard or soft (got '${String(k8s.podAntiAffinity)}')`,
      ),
    );
  }
  if (k8s.existingSecret !== undefined) {
    checkK8sResourceName(
      k8s.existingSecret,
      'k8s.existingSecret',
      validators.dnsSubdomainRe,
      locale,
    );
  }
  if (
    k8s.enableNetworkPolicy !== undefined &&
    typeof k8s.enableNetworkPolicy !== 'boolean'
  ) {
    throw new ConfigError(
      loc(
        locale,
        'k8s.enableNetworkPolicy 必须为布尔值 (true 或 false)',
        'k8s.enableNetworkPolicy must be a boolean (true or false)',
      ),
    );
  }
  if (k8s.serviceType === 'NodePort' && k8s.enableNetworkPolicy) {
    validators.warnings?.push(
      loc(
        locale,
        'k8s.serviceType=NodePort 且启用 NetworkPolicy: 已放行暴露端口的外部入站以免 NodePort 断流, 请配合节点防火墙/安全组限制来源网段',
        'k8s.serviceType=NodePort with enableNetworkPolicy=true: ingress on the exposed service port(s) is allowed to avoid dropping NodePort traffic; restrict source CIDRs via node firewall/security groups',
      ),
    );
  }
};

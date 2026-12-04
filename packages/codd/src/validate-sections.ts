/**
 * 清单子段内部校验器: 由 `validate.ts` 委托调用, 负责 `hardware`、标量字段、`apps`/`auth` 与 Kubernetes (`k8s`) 子段校验。
 * 不进入公开 `.d.ts` 发行面; Podman `nodes` 子段见 `validate-nodes.ts`。
 */
import { HARDWARE_BOUNDS } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { type AppInput, ConfigError, type DeployManifest } from './types.ts';
import {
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
  validateAppInput: (
    app: Partial<AppInput>,
    locale?: CoddLocale,
  ) => string | null;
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
  'podAntiAffinity',
  'existingSecret',
]);
const ALLOWED_APP_KEYS = new Set(['db', 'user', 'password']);
const ALLOWED_AUTH_KEYS = new Set([
  'rootUsername',
  'rootPassword',
  'backupUsername',
  'backupPassword',
  'keyFile',
  'existingSecret',
]);

const VALID_WORKLOADS = new Set(['balanced', 'write-heavy', 'read-heavy']);
const IMAGE_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._/:-]{0,254}$/;
const IMAGE_REF_RE =
  /^[A-Za-z0-9][A-Za-z0-9._/:-]{0,254}(?:@sha256:[0-9a-f]{64})?$/;
const IMAGE_TAG_RE =
  /^(?:[A-Za-z0-9_][A-Za-z0-9._-]{0,127}(?:@sha256:[0-9a-f]{64})?|@?sha256:[0-9a-f]{64})$/;
const TZ_RE = /^[A-Za-z0-9_+-]+(?:\/[A-Za-z0-9_+-]+){0,2}$/;
const RS_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,62}$/;
const BASE64_KEYFILE_RE = /^[A-Za-z0-9+/=]+$/;

/** 校验可选 `hardware` 对象字段白名单、必填数值边界 (`HARDWARE_BOUNDS`)、`workload` 枚举与 `expectedAppConnections` 正整数约束 */
export const validateHardwareSection = (
  hardware: unknown,
  locale?: CoddLocale,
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
        `hardware.workload 只允许 balanced、write-heavy 或 read-heavy, 当前为 '${String(hardware.workload)}'`,
        `hardware.workload only allows balanced, write-heavy, or read-heavy (got '${String(hardware.workload)}')`,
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

export const validateScalarFields = (
  m: DeployManifest,
  locale?: CoddLocale,
): void => {
  if (m.imageName !== undefined) {
    checkPattern(m.imageName, IMAGE_NAME_RE, 'imageName', {
      forbidDotDot: true,
      locale,
    });
  }
  if (m.imageTag !== undefined) {
    checkPattern(m.imageTag, IMAGE_TAG_RE, 'imageTag', { locale });
  }
  if (m.bunImage !== undefined) {
    checkPattern(m.bunImage, IMAGE_REF_RE, 'bunImage', {
      forbidDotDot: true,
      locale,
    });
  }
  if (m.tz !== undefined) checkPattern(m.tz, TZ_RE, 'tz', { locale });
  if (m.rsName !== undefined) {
    checkPattern(m.rsName, RS_NAME_RE, 'rsName', { locale });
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

export const validateAppsAndAuth = (
  apps: AppInput[],
  auth: DeployManifest['auth'],
  validators: SectionValidators,
  locale?: CoddLocale,
): void => {
  if (!Array.isArray(apps) || apps.length === 0) {
    throw new ConfigError(
      loc(
        locale,
        'apps 至少需要配置 1 个业务库',
        'apps must define at least 1 database',
      ),
    );
  }
  const seenDbs = new Set<string>();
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
    const db = (app as unknown as AppInput).db;
    if (seenDbs.has(db)) {
      throw new ConfigError(
        loc(
          locale,
          `apps 中存在重复数据库名: ${db}`,
          `Duplicate database name in apps: ${db}`,
        ),
      );
    }
    seenDbs.add(db);
  }

  if (auth === undefined) return;
  if (!isPlainObject(auth)) {
    throw new ConfigError(
      loc(locale, 'auth 必须是 JSON 对象', 'auth must be a JSON object'),
    );
  }
  checkAllowedKeys(auth, ALLOWED_AUTH_KEYS, 'auth', locale);

  const authAlnumKeys = [
    'rootUsername',
    'rootPassword',
    'backupUsername',
    'backupPassword',
  ] as const;
  for (const key of authAlnumKeys) {
    if (auth[key] !== undefined) {
      checkAlnum(auth[key], `auth.${key}`, validators.alnumRe, locale);
    }
  }
  if (auth.keyFile !== undefined) {
    if (typeof auth.keyFile !== 'string') {
      throw new ConfigError(
        loc(
          locale,
          'auth.keyFile 必须是字符串',
          'auth.keyFile must be a string',
        ),
      );
    }
    if (
      auth.keyFile !== '' &&
      (!BASE64_KEYFILE_RE.test(auth.keyFile) ||
        auth.keyFile.length < 16 ||
        auth.keyFile.length > 1024)
    ) {
      throw new ConfigError(
        loc(
          locale,
          'auth.keyFile 须为 16-1024 位单行 base64 字符串',
          'auth.keyFile must be a 16-1024 char single-line base64 string',
        ),
      );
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
};

/** 校验 `k8s` 子段字段白名单、DNS 标签/资源名、`serviceType`/`nodePort` (30000-32767) 与反亲和策略 */
export const validateK8sSection = (
  k8s: DeployManifest['k8s'],
  validators: SectionValidators,
  locale?: CoddLocale,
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
      50,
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
};

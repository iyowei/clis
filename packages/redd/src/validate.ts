/**
 * 部署清单 (`DeployManifest`) 细粒度校验模块。
 * 上游由 `generate.ts` 调用 `validateManifest`, 细粒度函数同时被 `redd-cli` 向导单源复用;
 * 关键约束: 严禁手写 `fingerprint`/`overrides` 与白名单外字段; 硬错误抛 `ConfigError`, 软风险记入 `warnings[]`。
 */
import {
  detectManifestPlaintextSecrets,
  formatManifestPlaintextWarning,
} from '@iyowei/db-state';

import { type ReddLocale, loc } from './locale.ts';
import {
  type AppInput,
  ConfigError,
  type DeployManifest,
  type DeployMode,
  type NetworkMode,
  type NodeOs,
  type PersistenceMode,
} from './types.ts';
import { validatePodmanNodesSection } from './validate-nodes.ts';
import {
  checkAllowedKeys,
  checkDnsLabel,
  checkIntRange,
  isPlainObject,
  isValidAlnum,
  validatePosixAbsPath,
  validateWindowsAbsPath,
} from './validate-primitives.ts';
import {
  validateAppsAndAuth,
  validateHardwareSection,
  validateK8sSection,
  validateScalarFields,
} from './validate-sections.ts';

const VALID_MODES = new Set([
  'single',
  'sentinel',
  'k8s-single',
  'k8s-sentinel',
]);
/** 系统保留的 Redis ACL 用户名集合 (禁止被业务应用角色名或用户名占用) */
export const RESERVED_ACL_USERS: ReadonlySet<string> = new Set([
  'default',
  'admin',
  'backup',
  'probe',
  'repl',
  'sentinel',
]);
const WARN_PORTS = new Set([6379, 16379, 26379]);

const ALLOWED_KEYS = new Set([
  '$schema',
  'mode',
  'name',
  'stackPrefix',
  'hardware',
  'persistence',
  'maxmemoryPolicy',
  'databases',
  'imageName',
  'imageTag',
  'tz',
  'port',
  'hostPort',
  'sentinelPort',
  'masterName',
  'networkMode',
  'multiNetAlias',
  'keepDaily',
  'keepWeekly',
  'backupMinFreeMb',
  'backupMaxTotalMb',
  'apps',
  'auth',
  'nodes',
  'k8s',
]);

/** 合规 DNS-1123 标签 */
export const DNS_LABEL_RE = /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;
/** 合规 DNS-1123 子域名 (K8s Secret / StorageClass 名称) */
export const DNS_SUBDOMAIN_RE =
  /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)*$/;
/** 合规点分十进制 IPv4 地址 (节点 `bindIp` 校验) */
export const IPV4_RE =
  /^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$/;
/** 非空纯 ASCII 字母数字串 (ACL 密码字符集, 杜绝空格与配置元字符注入) */
export const ALNUM_RE = /^[A-Za-z0-9]+$/;
/** 合规业务角色名与 ACL 用户名 (1-63 位字母、数字、下划线或连字符) */
export const APP_NAME_RE = /^[A-Za-z0-9_-]{1,63}$/;
/** 合规 ACL 键与频道命名空间前缀 (允许字母、数字及 `._:/-`, 末尾可选单个 `*`) */
export const ACL_KEY_PREFIX_RE = /^[A-Za-z0-9._:/-]+(?:\*)?$/;
/** 合规跨应用只读订阅频道名 (严格精确频道名, 仅允许 1-128 位字母/数字及 `._:/-`, 彻底禁止通配符与 ACL 元字符注入) */
export const ACL_SUBSCRIBE_CHANNEL_RE = /^[A-Za-z0-9._:/-]{1,128}$/;
/** 单个业务角色允许声明的跨应用订阅频道数量上限 */
export const MAX_SUBSCRIBE_CHANNELS = 32;
/** 安全 POSIX 绝对路径字符集 (以 `/` 开头, 禁止空白、引号与 Shell 元字符) */
export const SAFE_ABS_PATH_RE =
  /^\/[A-Za-z0-9._@+-]+(?:\/[A-Za-z0-9._@+-]+)*\/?$/;
/** 安全 Windows 盘符绝对路径字符集 (如 `C:\Users\dev\redd-backups` 或 `D:/backups/redd`, 禁止空白、引号与 Shell 元字符) */
export const SAFE_WIN_ABS_PATH_RE =
  /^[A-Za-z]:[\\/][A-Za-z0-9._@+-]+(?:[\\/][A-Za-z0-9._@+-]+)*[\\/]?$/;

/** 细粒度校验安全绝对路径 (采用系统核心目录黑名单, 放行用户与外挂数据目录; `windows` 校验安全盘符路径) */
export const validateSafeAbsPath = (
  val: unknown,
  nodeOs?: NodeOs,
  locale?: ReddLocale,
): string | null =>
  nodeOs === 'windows'
    ? validateWindowsAbsPath(val, SAFE_WIN_ABS_PATH_RE, locale)
    : validatePosixAbsPath(val, SAFE_ABS_PATH_RE, nodeOs, locale);

/** 细粒度校验单个业务 ACL 账号配置 */
export const validateAppInput = (
  app: Partial<AppInput>,
  locale?: ReddLocale,
): string | null => {
  const name = app.name;
  if (
    typeof name !== 'string' ||
    !APP_NAME_RE.test(name) ||
    name === 'CHANGE_ME'
  ) {
    return loc(
      locale,
      `业务角色名 '${String(name)}' 非法 (仅允许字母、数字、下划线与连字符, 长度 1-63)`,
      `Invalid app role name '${String(name)}' (1-63 chars: letters, digits, '_', '-')`,
    );
  }
  if (RESERVED_ACL_USERS.has(name)) {
    return loc(
      locale,
      `业务角色名 '${name}' 使用了系统保留角色名 (default / admin / backup / probe / repl / sentinel)`,
      `App role name '${name}' is reserved (default / admin / backup / probe / repl / sentinel)`,
    );
  }
  if (
    typeof app.user !== 'string' ||
    !APP_NAME_RE.test(app.user) ||
    app.user === 'CHANGE_ME'
  ) {
    return loc(
      locale,
      `业务角色 '${name}' 的 ACL 用户名须为 1-63 位字母/数字/_/-, 且不能为 CHANGE_ME`,
      `ACL username for '${name}' must be 1-63 chars (letters, digits, '_', '-') and not CHANGE_ME`,
    );
  }
  if (RESERVED_ACL_USERS.has(app.user)) {
    return loc(
      locale,
      `业务角色 '${name}' 的 ACL 用户名 '${app.user}' 使用了系统保留账号名`,
      `ACL username '${app.user}' for '${name}' uses a reserved system account name`,
    );
  }
  if (app.password !== undefined && !isValidAlnum(app.password, ALNUM_RE)) {
    return loc(
      locale,
      `业务角色 '${name}' 的密码必须为非空字母数字字符串, 且不能为 CHANGE_ME`,
      `Password for '${name}' must be a non-empty alphanumeric string and not CHANGE_ME`,
    );
  }
  if (app.keyPrefix !== undefined && app.keyPrefix !== '') {
    if (
      typeof app.keyPrefix !== 'string' ||
      app.keyPrefix.length > 64 ||
      !ACL_KEY_PREFIX_RE.test(app.keyPrefix)
    ) {
      return loc(
        locale,
        `业务角色 '${name}' 的 keyPrefix '${String(app.keyPrefix)}' 格式非法 (仅允许 1-64 位字母/数字/._:/- 及可选末尾 '*')`,
        `Invalid keyPrefix '${String(app.keyPrefix)}' for '${name}' (1-64 chars: letters, digits, '._:/-', optional trailing '*')`,
      );
    }
  }
  if (app.readOnly !== undefined && typeof app.readOnly !== 'boolean') {
    return loc(
      locale,
      `业务角色 '${name}' 的 readOnly 必须为布尔值`,
      `readOnly for '${name}' must be a boolean`,
    );
  }
  if (app.subscribeChannels !== undefined) {
    if (!Array.isArray(app.subscribeChannels)) {
      return loc(
        locale,
        `业务角色 '${name}' 的 subscribeChannels 必须为字符串数组`,
        `subscribeChannels for '${name}' must be an array of strings`,
      );
    }
    if (app.subscribeChannels.length > MAX_SUBSCRIBE_CHANNELS) {
      return loc(
        locale,
        `业务角色 '${name}' 的 subscribeChannels 数量超过上限 (${MAX_SUBSCRIBE_CHANNELS})`,
        `subscribeChannels for '${name}' exceeds maximum limit (${MAX_SUBSCRIBE_CHANNELS})`,
      );
    }
    const seenChannels = new Set<string>();
    for (let i = 0; i < app.subscribeChannels.length; i += 1) {
      const ch = app.subscribeChannels[i];
      if (
        typeof ch !== 'string' ||
        !ACL_SUBSCRIBE_CHANNEL_RE.test(ch) ||
        ch.startsWith('__sentinel__:')
      ) {
        return loc(
          locale,
          `业务角色 '${name}' 的 subscribeChannels[${i}] '${String(ch)}' 非法 (仅允许 1-128 位精确频道名 [A-Za-z0-9._:/-], 禁止通配符、空白、ACL 元字符及 __sentinel__: 前缀)`,
          `Invalid subscribeChannels[${i}] '${String(ch)}' for '${name}' (1-128 chars from [A-Za-z0-9._:/-]; wildcards, whitespace, ACL metacharacters, and '__sentinel__:' prefix are forbidden)`,
        );
      }
      if (seenChannels.has(ch)) {
        return loc(
          locale,
          `业务角色 '${name}' 的 subscribeChannels 中存在重复频道: '${ch}'`,
          `Duplicate channel '${ch}' in subscribeChannels for '${name}'`,
        );
      }
      seenChannels.add(ch);
    }
  }
  return null;
};

/** 细粒度校验节点 bindIp */
export const validateNodeBindIp = (
  bindIp: unknown,
  mode: DeployMode,
  locale?: ReddLocale,
): string | null => {
  if (typeof bindIp !== 'string' || !IPV4_RE.test(bindIp)) {
    return loc(
      locale,
      `bindIp 必须是合法 IPv4 地址, 当前为 '${String(bindIp)}'`,
      `bindIp must be a valid IPv4 address (got '${String(bindIp)}')`,
    );
  }
  if (mode === 'sentinel' && (bindIp === '127.0.0.1' || bindIp === '0.0.0.0')) {
    return loc(
      locale,
      `bindIp 在 sentinel 模式下不能是 ${bindIp}, 请填私网或 WireGuard IP`,
      `bindIp cannot be ${bindIp} in sentinel mode; provide a private LAN or WireGuard IP`,
    );
  }
  return null;
};

const assertConsistentExistingSecret = (
  auth: DeployManifest['auth'],
  k8s: DeployManifest['k8s'],
  locale?: ReddLocale,
): void => {
  const authSec = auth?.existingSecret?.trim() || '';
  const k8sSec = k8s?.existingSecret?.trim() || '';
  if (authSec !== '' && k8sSec !== '' && authSec !== k8sSec) {
    throw new ConfigError(
      loc(
        locale,
        `auth.existingSecret ('${authSec}') 与 k8s.existingSecret ('${k8sSec}') 冲突, 请仅保留一处或保持一致`,
        `Conflicting auth.existingSecret ('${authSec}') and k8s.existingSecret ('${k8sSec}'); configure only one or make them match`,
      ),
    );
  }
};

/** 全量校验部署清单合法性并返回非阻断告警列表 (`warnings[]`); 任意违规即抛 `ConfigError` */
export const validateManifest = (
  manifest: DeployManifest,
  locale?: ReddLocale,
): string[] => {
  const warnings: string[] = [];
  if (!isPlainObject(manifest)) {
    throw new ConfigError(
      loc(
        locale,
        'deploy.json 顶层必须是 JSON 对象',
        'deploy.json root must be a JSON object',
      ),
    );
  }
  const rawObj = manifest as unknown as Record<string, unknown>;
  if ('fingerprint' in rawObj) {
    throw new ConfigError(
      loc(
        locale,
        'fingerprint 由生成器自动生成并锁存同目录伴生锁 (*.lock.json), 不得在清单中手写配置 (确需换指纹请用 CLI 参数 --new-fingerprint)',
        'fingerprint is managed automatically in the companion lock file (*.lock.json) and cannot be set in the manifest (use --new-fingerprint to regenerate)',
      ),
    );
  }
  if ('overrides' in rawObj) {
    throw new ConfigError(
      loc(
        locale,
        'overrides 不允许在清单中手写覆盖: 所有资源/maxmemory/io-threads/内核参数均须通过 hardware 公式自动推导',
        'overrides cannot be set manually in the manifest; all sizing parameters are derived automatically from hardware',
      ),
    );
  }
  checkAllowedKeys(rawObj, ALLOWED_KEYS, 'manifest', locale);
  if (rawObj.$schema !== undefined && typeof rawObj.$schema !== 'string') {
    throw new ConfigError(
      loc(locale, '$schema 必须为字符串', '$schema must be a string'),
    );
  }

  if (typeof manifest.mode !== 'string' || !VALID_MODES.has(manifest.mode)) {
    throw new ConfigError(
      loc(
        locale,
        `不支持的 mode: ${String(manifest.mode)}`,
        `Unsupported mode: ${String(manifest.mode)}`,
      ),
    );
  }
  checkDnsLabel(manifest.name, 'name', 32, DNS_LABEL_RE, locale);
  if (manifest.stackPrefix !== undefined) {
    checkDnsLabel(
      manifest.stackPrefix,
      'stackPrefix',
      32,
      DNS_LABEL_RE,
      locale,
    );
  }
  validateHardwareSection(manifest.hardware, locale);
  validateScalarFields(manifest, locale);

  const persistence: PersistenceMode = manifest.persistence ?? 'memory-only';
  if (
    persistence === 'memory-only' &&
    manifest.maxmemoryPolicy === 'noeviction'
  ) {
    warnings.push(
      loc(
        locale,
        '纯内存模式 (memory-only) 配置了 noeviction: 达到 maxmemory 后写入将直接报 OOM 错误, 缓存场景建议改用 allkeys-lru 或 allkeys-lfu',
        'memory-only mode uses noeviction: writes will fail with OOM once maxmemory is reached; consider allkeys-lru or allkeys-lfu for caches',
      ),
    );
  }
  if (
    persistence !== 'memory-only' &&
    manifest.maxmemoryPolicy !== undefined &&
    manifest.maxmemoryPolicy.startsWith('allkeys-')
  ) {
    warnings.push(
      loc(
        locale,
        `持久化模式 (${persistence}) 配置了 ${manifest.maxmemoryPolicy}, 内存满时将淘汰未设 TTL 的持久键; 若保存核心状态建议改用 noeviction 或 volatile-lru`,
        `Persistence (${persistence}) uses ${manifest.maxmemoryPolicy}, which can evict non-TTL durable keys when full; consider noeviction or volatile-lru for durable state`,
      ),
    );
  }

  const networkMode: NetworkMode = manifest.networkMode ?? 'bridge';
  if (networkMode !== 'bridge' && networkMode !== 'host') {
    throw new ConfigError(
      loc(
        locale,
        `networkMode 只允许 bridge 或 host, 当前为 '${String(networkMode)}'`,
        `networkMode only allows bridge or host (got '${String(networkMode)}')`,
      ),
    );
  }

  const port = checkIntRange(
    manifest.port ?? 6479,
    1024,
    65535,
    'port',
    locale,
  );
  const hostPort = checkIntRange(
    manifest.hostPort ?? port,
    1024,
    65535,
    'hostPort',
    locale,
  );
  const isSentinelMode =
    manifest.mode === 'sentinel' || manifest.mode === 'k8s-sentinel';
  const sentinelPort = checkIntRange(
    manifest.sentinelPort ?? 26479,
    1024,
    65535,
    'sentinelPort',
    locale,
  );

  if (WARN_PORTS.has(port) || port >= 32768) {
    warnings.push(
      loc(
        locale,
        `port=${port} 位于默认扫描/Cluster 总线/系统临时端口区间, 推荐使用 6479 或 10002-29997 安全端口`,
        `port=${port} is in a commonly scanned, cluster-bus, or ephemeral port range; 6479 or a port in 10002-29997 is recommended`,
      ),
    );
  }
  if (isSentinelMode) {
    if (sentinelPort === port) {
      throw new ConfigError(
        loc(
          locale,
          `sentinelPort (${sentinelPort}) 不能与 Redis port (${port}) 相同`,
          `sentinelPort (${sentinelPort}) must differ from Redis port (${port})`,
        ),
      );
    }
    if (WARN_PORTS.has(sentinelPort) || sentinelPort >= 32768) {
      warnings.push(
        loc(
          locale,
          `sentinelPort=${sentinelPort} 位于默认扫描或系统临时端口区间, 推荐使用 26479`,
          `sentinelPort=${sentinelPort} is in a default scanned or ephemeral port range; 26479 is recommended`,
        ),
      );
    }
  }
  if (hostPort !== port && manifest.mode === 'sentinel') {
    throw new ConfigError(
      loc(
        locale,
        'sentinel 模式下三机 hostPort 必须与 port 一致',
        'In sentinel mode, hostPort must match port on all nodes',
      ),
    );
  }
  if (hostPort !== port && networkMode === 'host') {
    throw new ConfigError(
      loc(
        locale,
        'networkMode=host 下容器直接使用宿主机网络栈, hostPort 必须与 port 一致',
        'With networkMode=host, containers share the host network stack so hostPort must match port',
      ),
    );
  }

  const sectionValidators = {
    dnsLabelRe: DNS_LABEL_RE,
    dnsSubdomainRe: DNS_SUBDOMAIN_RE,
    alnumRe: ALNUM_RE,
    aclUserRe: APP_NAME_RE,
    validateAppInput,
    warnings,
  };
  validateAppsAndAuth(manifest.apps, manifest.auth, sectionValidators, locale);
  validateK8sSection(manifest.k8s, isSentinelMode, sectionValidators, locale);
  assertConsistentExistingSecret(manifest.auth, manifest.k8s, locale);
  if (
    manifest.mode === 'single' ||
    manifest.mode === 'sentinel' ||
    manifest.nodes !== undefined
  ) {
    validatePodmanNodesSection({
      nodes: manifest.nodes,
      mode: manifest.mode,
      networkMode,
      port,
      hostPort,
      warnings,
      validators: { validateSafeAbsPath, validateNodeBindIp },
      locale,
    });
  }

  const plaintextFields = detectManifestPlaintextSecrets(manifest);
  if (plaintextFields.length > 0) {
    warnings.push(formatManifestPlaintextWarning(plaintextFields, locale));
  }

  return warnings;
};

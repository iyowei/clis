/**
 * 部署清单 (`DeployManifest`) 细粒度校验与 Bun 引擎兼容性检查。
 * 上游由 `generate.ts` 调用 `validateManifest`, 细粒度函数同时被 `codd-cli` 向导单源复用;
 * 下游将 `k8s`/`hardware`/`apps`/`auth`/标量字段委托给 `validate-sections.ts`, 将 Podman `nodes` 子段校验委托给 `validate-nodes.ts`。
 * 关键约束: 严禁手写 `fingerprint`/`overrides` 与白名单外字段; 硬错误抛 `ConfigError`, 软风险记入 `warnings[]`。
 */
import { posix } from 'node:path';

import {
  detectManifestPlaintextSecrets,
  formatManifestPlaintextWarning,
} from '@iyowei/db-state';

import { type CoddLocale, loc } from './locale.ts';
import {
  type AppInput,
  ConfigError,
  type DeployManifest,
  type DeployMode,
  type NetworkMode,
  type NodeOs,
} from './types.ts';
import { validatePodmanNodesSection } from './validate-nodes.ts';
import {
  checkAllowedKeys,
  checkDnsLabel,
  checkIntRange,
  hasPathTraversal,
  isPlainObject,
  isValidAlnum,
} from './validate-primitives.ts';
import {
  validateAppsAndAuth,
  validateHardwareSection,
  validateK8sSection,
  validateScalarFields,
} from './validate-sections.ts';

const VALID_MODES = new Set(['single', 'replica-set', 'k8s-single', 'k8s-rs']);
export const RESERVED_DBS: ReadonlySet<string> = new Set([
  'admin',
  'local',
  'config',
]);
const WARN_PORTS = new Set([27017, 27018, 27019]);

const ALLOWED_KEYS = new Set([
  '$schema',
  'mode',
  'name',
  'stackPrefix',
  'hardware',
  'imageName',
  'imageTag',
  'bunImage',
  'tz',
  'port',
  'hostPort',
  'rsName',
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

/** 合规 DNS-1123 标签: 首尾为小写字母或数字, 中间允许连字符 */
export const DNS_LABEL_RE = /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;
/** 合规 DNS-1123 子域名 (K8s Secret / StorageClass 名称) */
export const DNS_SUBDOMAIN_RE = /^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$/;
export const IPV4_RE =
  /^(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)$/;
export const ALNUM_RE = /^[A-Za-z0-9]+$/;
export const DB_NAME_RE = /^[A-Za-z0-9_-]+$/;
export const SAFE_ABS_PATH_RE =
  /^\/[A-Za-z0-9._@+-]+(?:\/[A-Za-z0-9._@+-]+)*\/?$/;

/** 系统危险目录、伪文件系统与示例占位路径黑名单 (按精确路径段边界匹配, 宽松放行任意数据目录) */
const COMMON_FORBIDDEN_ABS_PREFIXES: readonly string[] = [
  '/proc',
  '/sys',
  '/dev',
  '/boot',
  '/etc',
  '/private/etc',
  '/bin',
  '/sbin',
  '/lib',
  '/lib64',
  '/usr/bin',
  '/usr/sbin',
  '/usr/lib',
  '/usr/lib64',
  '/path/to',
];

/** macOS 只读系统核心卷与应用程序目录黑名单 */
const MACOS_FORBIDDEN_ABS_PREFIXES: readonly string[] = [
  '/System',
  '/Applications',
];

const findForbiddenAbsPrefix = (
  normalized: string,
  prefixes: readonly string[],
  caseInsensitive = false,
): string | null => {
  const hay = caseInsensitive ? normalized.toLowerCase() : normalized;
  for (const prefix of prefixes) {
    const needle = caseInsensitive ? prefix.toLowerCase() : prefix;
    if (hay === needle || hay.startsWith(`${needle}/`)) {
      return prefix;
    }
  }
  return null;
};

const hasDotSegment = (val: string): boolean =>
  val.split('/').some((seg) => seg === '.' || seg === '..');

/** 细粒度校验安全绝对路径 (供 CLI 向导与清单校验共用: 采用系统核心目录黑名单, 宽松放行用户与外挂数据目录) */
export const validateSafeAbsPath = (
  val: unknown,
  nodeOs?: NodeOs,
  locale?: CoddLocale,
): string | null => {
  if (
    typeof val !== 'string' ||
    !SAFE_ABS_PATH_RE.test(val) ||
    hasPathTraversal(val) ||
    hasDotSegment(val) ||
    val.includes('CHANGE_ME')
  ) {
    return loc(
      locale,
      "必须是安全的绝对路径 (以 / 开头, 不含 '.' / '..'、空格、引号或 Shell 元字符, 且不含 CHANGE_ME)",
      "must be a safe absolute path starting with '/' (no '.' / '..', spaces, quotes, shell metacharacters, or CHANGE_ME)",
    );
  }
  const normalized = posix.normalize(val).replace(/\/+$/, '');
  if (normalized === '') {
    return loc(
      locale,
      "不能使用文件系统根目录 '/', 请改用数据目录 (如 /Users/...、/Volumes/...、/home/...、/opt/... 或 /var/...)",
      "cannot use filesystem root '/'; choose a data directory (e.g. /Users/..., /Volumes/..., /home/..., /opt/..., or /var/...)",
    );
  }
  const commonHit = findForbiddenAbsPrefix(
    normalized,
    COMMON_FORBIDDEN_ABS_PREFIXES,
    nodeOs === 'macos',
  );
  if (commonHit === '/path/to') {
    return loc(
      locale,
      "不能使用示例占位路径 '/path/to', 请填写真实服务器绝对路径",
      "cannot use placeholder path '/path/to'; provide a real absolute path on the target server",
    );
  }
  if (commonHit !== null) {
    return loc(
      locale,
      `不能使用受保护的系统核心目录 '${commonHit}', 请改用数据目录 (如 /Users/...、/Volumes/...、/home/...、/opt/... 或 /var/...)`,
      `cannot use protected system directory '${commonHit}'; choose a data directory (e.g. /Users/..., /Volumes/..., /home/..., /opt/..., or /var/...)`,
    );
  }
  if (nodeOs === 'macos') {
    const macHit = findForbiddenAbsPrefix(
      normalized,
      MACOS_FORBIDDEN_ABS_PREFIXES,
      true,
    );
    if (macHit !== null) {
      return loc(
        locale,
        `macOS 节点路径不能位于系统核心目录 '${macHit}' 下, 请改用 /Users/...、/Volumes/... 或 /opt/... 等数据目录`,
        `on macOS cannot be inside system directory '${macHit}'; use /Users/..., /Volumes/..., or /opt/...`,
      );
    }
  }
  return null;
};

/** 细粒度校验单个业务库与账号配置 (供 CLI 向导与清单校验共用) */
export const validateAppInput = (
  app: Partial<AppInput>,
  locale?: CoddLocale,
): string | null => {
  const db = app.db;
  if (
    typeof db !== 'string' ||
    db.length === 0 ||
    db.length > 63 ||
    !DB_NAME_RE.test(db)
  ) {
    return loc(
      locale,
      `业务库名 '${String(db)}' 非法 (仅允许字母、数字、下划线与连字符, 长度 1-63)`,
      `Invalid database name '${String(db)}' (1-63 chars: letters, digits, '_', '-')`,
    );
  }
  if (RESERVED_DBS.has(db)) {
    return loc(
      locale,
      `业务库名 '${db}' 使用了保留系统库名 (admin / local / config)`,
      `Database name '${db}' is reserved (admin / local / config)`,
    );
  }
  if (!isValidAlnum(app.user, ALNUM_RE)) {
    return loc(
      locale,
      `业务库 '${db}' 的账号名必须为非空字母数字字符串, 且不能为 CHANGE_ME`,
      `Username for database '${db}' must be a non-empty alphanumeric string and not CHANGE_ME`,
    );
  }
  if (app.password !== undefined && !isValidAlnum(app.password, ALNUM_RE)) {
    return loc(
      locale,
      `业务库 '${db}' 的密码必须为非空字母数字字符串, 且不能为 CHANGE_ME`,
      `Password for database '${db}' must be a non-empty alphanumeric string and not CHANGE_ME`,
    );
  }
  return null;
};

/** 细粒度校验节点 bindIp (供 CLI 向导与清单校验共用) */
export const validateNodeBindIp = (
  bindIp: unknown,
  mode: DeployMode,
  locale?: CoddLocale,
): string | null => {
  if (typeof bindIp !== 'string' || !IPV4_RE.test(bindIp)) {
    return loc(
      locale,
      `bindIp 必须是合法 IPv4 地址, 当前为 '${String(bindIp)}'`,
      `bindIp must be a valid IPv4 address (got '${String(bindIp)}')`,
    );
  }
  if (
    mode === 'replica-set' &&
    (bindIp === '127.0.0.1' || bindIp === '0.0.0.0')
  ) {
    return loc(
      locale,
      `replica-set 模式 bindIp 不能是 ${bindIp}, 请填私网或 WireGuard IP`,
      `replica-set bindIp cannot be ${bindIp}; provide a private LAN or WireGuard IP`,
    );
  }
  return null;
};

const parseSemverTuple = (ver: string): [number, number, number] | null => {
  const m = /^v?(\d+)\.(\d+)\.(\d+)/.exec(ver.trim());
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null;
};

const compareSemver = (
  a: [number, number, number],
  b: [number, number, number],
): number => {
  if (a[0] !== b[0]) return a[0] - b[0];
  if (a[1] !== b[1]) return a[1] - b[1];
  return a[2] - b[2];
};

const matchesUpperBound = (
  prefix: string,
  cur: [number, number, number],
  min: [number, number, number],
): boolean => {
  if (prefix === '^') {
    if (min[0] > 0) return cur[0] === min[0];
    if (min[1] > 0) return cur[0] === 0 && cur[1] === min[1];
    return cur[0] === 0 && cur[1] === 0 && cur[2] === min[2];
  }
  if (prefix === '~') {
    return cur[0] === min[0] && cur[1] === min[1];
  }
  return true;
};

/**
 * 纯工具函数: 显式检查给定 Bun 版本是否满足目标引擎范围 (支持 `>=` / `^` / `~` 与无前缀下限, 无前缀按 `>=` 处理)。
 */
export const assertBunEngineCompatible = (
  requiredRange: string | undefined,
  currentBunVersion: string | undefined = process.versions.bun,
  locale?: CoddLocale,
): void => {
  if (!requiredRange || !currentBunVersion) return;
  const trimmed = requiredRange.trim();
  const opMatch = /^(>=|\^|~)?\s*(.+)$/.exec(trimmed);
  if (!opMatch) return;
  const prefix = opMatch[1] ?? '>=';
  const min = parseSemverTuple(opMatch[2]!);
  const cur = parseSemverTuple(currentBunVersion);
  if (!min || !cur) return;

  const ok =
    compareSemver(cur, min) >= 0 && matchesUpperBound(prefix, cur, min);
  if (!ok) {
    throw new ConfigError(
      loc(
        locale,
        `当前 Bun 版本 (${currentBunVersion}) 不满足引擎要求 (${requiredRange}), 请执行 bun upgrade 调整版本后再运行`,
        `Current Bun version (${currentBunVersion}) does not satisfy engine requirement (${requiredRange}); run 'bun upgrade' before continuing`,
      ),
    );
  }
};

/**
 * 全量校验部署清单合法性并返回非阻断告警列表 (`warnings[]`); 任意配置违规即抛 `ConfigError`。
 *
 * 端口与网络约束: `port` 默认 27117, `hostPort` 默认同 `port`, `networkMode` 默认 `'bridge'`;
 * `replica-set` 或 `networkMode=host` 下要求 `hostPort === port`; 命中 27017-27019 或 `>= 32768` 记告警。
 *
 * ### 数据流转示例
 * ```text
 * Input:  manifest = { mode: 'single', name: 'app', port: 27017,
 *                      apps: [{ db: 'shop', user: 'shopuser' }],
 *                      nodes: [{ os: 'linux', backupDir: '/home/ops/srv/backups' }] }
 * Step 1: 拦截手写 fingerprint/overrides -> 顶层字段白名单 -> 校验 mode/name/标量字段/port 范围
 * Step 2: validateAppsAndAuth 校验业务库名 (非 admin/local/config 且无重复) 与 auth 凭证字符集
 * Step 3: validateK8sSection + validatePodmanNodesSection (single 恰 1 节点, 校验路径/IP/SSH)
 * Output: warnings = ['port=27017 位于默认扫描/保留/系统临时端口区间, 推荐使用 27117']
 * ```
 */
export const validateManifest = (
  manifest: DeployManifest,
  locale?: CoddLocale,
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
        'fingerprint 由生成器自动生成并锁存于伴生锁 (<stem>.lock.json), 不得在清单中手写 (确需换指纹请用 CLI 参数 --new-fingerprint)',
        'fingerprint is managed automatically in the companion lock file (<stem>.lock.json) and cannot be set in the manifest (use --new-fingerprint to regenerate)',
      ),
    );
  }
  if ('overrides' in rawObj) {
    throw new ConfigError(
      loc(
        locale,
        'overrides 不允许在 deploy.json 手写覆盖: 所有资源/缓存/连接/oplog 均须通过 hardware 公式自动推导',
        'overrides cannot be set manually in deploy.json; all sizing parameters are derived automatically from hardware',
      ),
    );
  }
  checkAllowedKeys(rawObj, ALLOWED_KEYS, 'deploy.json', locale);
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
    manifest.port ?? 27117,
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
  if (WARN_PORTS.has(port) || port >= 32768) {
    warnings.push(
      loc(
        locale,
        `port=${port} 位于默认扫描/保留/系统临时端口区间, 推荐使用 27117`,
        `port=${port} is in a commonly scanned, reserved, or ephemeral port range; 27117 is recommended`,
      ),
    );
  }
  if (hostPort !== port && manifest.mode === 'replica-set') {
    throw new ConfigError(
      loc(
        locale,
        'replica-set 模式下三机 hostPort 必须与 port 一致',
        'In replica-set mode, hostPort must match port on all nodes',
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
    validateAppInput,
  };
  validateAppsAndAuth(manifest.apps, manifest.auth, sectionValidators, locale);
  validateK8sSection(manifest.k8s, sectionValidators, locale);
  if (
    manifest.mode === 'single' ||
    manifest.mode === 'replica-set' ||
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

  const plaintextSecretFields = detectManifestPlaintextSecrets(manifest);
  if (plaintextSecretFields.length > 0) {
    warnings.push(
      formatManifestPlaintextWarning(plaintextSecretFields, locale),
    );
  }

  return warnings;
};

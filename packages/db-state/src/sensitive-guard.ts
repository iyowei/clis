/**
 * 无敏落盘物理红线断言 (`assertNoSensitiveKeys`) 与清单明文凭据扫描 (`detectManifestPlaintextSecrets`)。
 * 任何写入 `<stem>.lock.json`、全局 `index.json` 或 `--global-only` 锁的对象都必须先通过本守卫。
 */
import { DbStateError, type DbStateLocale, dbLoc } from './types.ts';

/** 仅携带 K8s 资源名称/开关、绝不携带密钥值的合法元数据键白名单 */
const SAFE_METADATA_KEYS = new Set([
  'secretName',
  'usesExternalSecret',
  'existingSecret',
]);

/** 禁止落盘进锁文件与全局索引的敏感键名模式 */
const FORBIDDEN_KEY_RE =
  /(?:password|passwd|keyfile|key_file|private[_-]?key|secret|credential|auth[_-]?pass|masterauth|requirepass|token)/i;

/** 禁止出现在锁/索引字符串值中的凭据字面量模式 */
const URI_CREDENTIALS_RE = /\b[a-z][a-z0-9+.-]*:\/\/[^/\s:@]+:[^/\s@]+@/i;
const ACL_INLINE_PASS_RE = /(?:^|\s)>[A-Za-z0-9]{8,}(?:\s|$)/;
const SECRET_ENV_ASSIGN_RE =
  /\b(?:MONGO_INITDB_ROOT_PASSWORD|MONGO_APP_PASSWORD|MONGO_EXTRA_APPS|MONGO_BACKUP_PASSWORD|MONGO_KEYFILE|REDIS_ADMIN_PASSWORD|REDIS_PROBE_PASSWORD|REDIS_BACKUP_PASSWORD|REDIS_REPL_PASSWORD|REDIS_SENTINEL_PASSWORD|REDIS_APP_PASSWORDS)\s*=/;

export interface SensitiveCheckOptions {
  locale?: DbStateLocale;
  /** 本次运行期刚生成的敏感值列表 (若有), 递归断言绝不泄漏进待落盘对象 */
  extraForbiddenValues?: readonly string[];
}

const isSensitiveKeyName = (key: string): boolean => {
  if (SAFE_METADATA_KEYS.has(key)) return false;
  return FORBIDDEN_KEY_RE.test(key);
};

const inspectStringValue = (
  val: string,
  path: string,
  extraForbidden: readonly string[],
): string | null => {
  if (URI_CREDENTIALS_RE.test(val)) {
    return `${path} (contains credential URI)`;
  }
  if (ACL_INLINE_PASS_RE.test(val)) {
    return `${path} (contains inline ACL password)`;
  }
  if (SECRET_ENV_ASSIGN_RE.test(val)) {
    return `${path} (contains secret env assignment)`;
  }
  for (const secret of extraForbidden) {
    if (secret.length >= 6 && val.includes(secret)) {
      return `${path} (contains ephemeral secret literal)`;
    }
  }
  return null;
};

/**
 * 递归校验待落盘对象不包含任何敏感键名或凭据字面量; 一旦违规立即抛出 `DbStateError` 阻断写盘。
 */
export function assertNoSensitiveKeys(
  value: unknown,
  contextLabel: string,
  opts: SensitiveCheckOptions = {},
): void {
  const extraForbidden = (opts.extraForbiddenValues ?? []).filter(
    (s) => s.trim().length > 0,
  );
  const visited = new WeakSet<object>();

  const walk = (node: unknown, path: string): void => {
    if (node === null || node === undefined) return;
    if (typeof node === 'string') {
      const hit = inspectStringValue(node, path, extraForbidden);
      if (hit !== null) {
        throw new DbStateError(
          dbLoc(
            opts.locale,
            `安全红线拦截: 禁止向 ${contextLabel} 写入敏感凭据 (${hit})`,
            `Security red-line violation: refused to write sensitive credential into ${contextLabel} (${hit})`,
          ),
        );
      }
      return;
    }
    if (typeof node !== 'object') return;
    if (visited.has(node)) return;
    visited.add(node);

    if (Array.isArray(node)) {
      for (let i = 0; i < node.length; i += 1) {
        walk(node[i], `${path}[${i}]`);
      }
      return;
    }

    for (const [key, child] of Object.entries(
      node as Record<string, unknown>,
    )) {
      const childPath = path ? `${path}.${key}` : key;
      if (isSensitiveKeyName(key)) {
        throw new DbStateError(
          dbLoc(
            opts.locale,
            `安全红线拦截: 禁止向 ${contextLabel} 写入敏感键 '${childPath}'`,
            `Security red-line violation: refused to write sensitive key '${childPath}' into ${contextLabel}`,
          ),
        );
      }
      walk(child, childPath);
    }
  };

  walk(value, '$');
}

const AUTH_SECRET_FIELDS = [
  'rootPassword',
  'backupPassword',
  'keyFile',
  'adminPassword',
  'probePassword',
  'replPassword',
  'sentinelPassword',
] as const;

/**
 * 扫描 `codd` / `redd` 部署清单中的显式明文凭据字段, 返回命中路径列表 (如 `auth.rootPassword`, `apps[0].password`)。
 */
export function detectManifestPlaintextSecrets(manifest: unknown): string[] {
  if (
    manifest === null ||
    typeof manifest !== 'object' ||
    Array.isArray(manifest)
  ) {
    return [];
  }
  const obj = manifest as Record<string, unknown>;
  const hits: string[] = [];

  const auth = obj.auth;
  if (auth !== null && typeof auth === 'object' && !Array.isArray(auth)) {
    const authObj = auth as Record<string, unknown>;
    for (const field of AUTH_SECRET_FIELDS) {
      const val = authObj[field];
      if (typeof val === 'string' && val.trim() !== '') {
        hits.push(`auth.${field}`);
      }
    }
  }

  const apps = obj.apps;
  if (Array.isArray(apps)) {
    for (let i = 0; i < apps.length; i += 1) {
      const app = apps[i];
      if (app === null || typeof app !== 'object' || Array.isArray(app)) {
        continue;
      }
      const pwd = (app as Record<string, unknown>).password;
      if (typeof pwd === 'string' && pwd.trim() !== '') {
        hits.push(`apps[${i}].password`);
      }
    }
  }

  return hits;
}

/** 格式化清单明文凭据告警文案 (中英双语) */
export function formatManifestPlaintextWarning(
  fields: readonly string[],
  locale?: DbStateLocale,
): string {
  const joined = fields.join(', ');
  return dbLoc(
    locale,
    `清单包含显式明文凭据字段 (${joined}): 切勿将含明文凭据的清单提交进 Git 版本库; 建议删除这些字段交由工具一次性生成并仅留存于服务器 .env.secrets 或 K8s Secret`,
    `Manifest contains explicit plaintext secret fields (${joined}): never commit plaintext credentials to Git; consider removing them so the tool generates one-time credentials stored only in server .env.secrets or K8s Secret`,
  );
}

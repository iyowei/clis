/**
 * MongoDB URI 严格解析、凭据 URL 编码、SSH 隧道连接重写 (`directConnection=true`)
 * 与全链路日志脱敏 (`[**REDACTED**]`) 原语。
 * 严禁私有容器协议 URI (`docker://` / `podman://` / `ssh+mongodb://` / `k8s://`)。
 */
import { type CoddLocale, loc } from './locale.ts';
import {
  MigrateError,
  type MongoHostPort,
  type ParsedMongoUri,
} from './migrate-types.ts';

const PROPRIETARY_SCHEME_RE =
  /^(docker|podman|ssh\+mongodb|mongodb\+ssh|k8s|kubectl|container):\/\//i;
const VALID_MONGO_SCHEME_RE = /^(mongodb(?:\+srv)?):\/\//i;
const MONGO_URI_CRED_RE = /(mongodb(?:\+srv)?:\/\/)([^/\s?'"`]+)@/gi;
const HOST_TOKEN_RE = /^[A-Za-z0-9._-]+$/;
const IPV6_HOST_RE = /^\[[0-9A-Fa-f:.%]+\]$/;

const decodeSafe = (raw: string): string => {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
};

const escapeRegExp = (raw: string): string =>
  raw.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

const MONGO_SHORT_SECRET_CONTEXT_RE = (
  raw: string,
  encoded: string,
): RegExp => {
  const alts =
    raw === encoded
      ? [raw]
      : [raw, encoded].sort((a, b) => b.length - a.length);
  const altExpr = alts.map(escapeRegExp).join('|');
  return new RegExp(
    `((?:password|passwd|pwd|secret)\\b["']?\\s*[:=]\\s*["']?)(?:${altExpr})(?=["'\\s,;&)]|$)`,
    'gi',
  );
};

/** 将文本中所有 MongoDB URI 凭据段与已知明文口令统一打码为 `[**REDACTED**]` */
export const redactMongoUris = (
  text: string,
  extraSecrets?: readonly string[],
): string => {
  let out = text.replace(MONGO_URI_CRED_RE, '$1[**REDACTED**]@');
  if (extraSecrets !== undefined) {
    for (const secret of extraSecrets) {
      if (secret.length === 0) continue;
      const encoded = encodeURIComponent(secret);
      if (secret.length >= 4) {
        out = out.replaceAll(secret, '[**REDACTED**]');
        if (encoded !== secret) {
          out = out.replaceAll(encoded, '[**REDACTED**]');
        }
      } else {
        // 短密码 (1~3 字符) 仅在凭据上下文标记后精确替换, 避免全局误伤普通文本
        out = out.replace(
          MONGO_SHORT_SECRET_CONTEXT_RE(secret, encoded),
          '$1[**REDACTED**]',
        );
      }
    }
  }
  return out;
};

const parseHostPortEntry = (
  rawEntry: string,
  scheme: 'mongodb' | 'mongodb+srv',
  locale?: CoddLocale,
): MongoHostPort => {
  const entry = rawEntry.trim();
  if (!entry) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'MongoDB URI 中包含空主机条目',
        'MongoDB URI contains an empty host entry',
      ),
    );
  }
  if (entry.startsWith('[')) {
    const closeIdx = entry.indexOf(']');
    if (closeIdx === -1) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `MongoDB URI 中的 IPv6 主机格式非法: ${entry}`,
          `Invalid IPv6 host in MongoDB URI: ${entry}`,
        ),
      );
    }
    const host = entry.slice(0, closeIdx + 1);
    const tail = entry.slice(closeIdx + 1);
    if (!IPV6_HOST_RE.test(host)) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `MongoDB URI 中的 IPv6 主机非法: ${host}`,
          `Invalid IPv6 host in MongoDB URI: ${host}`,
        ),
      );
    }
    if (tail === '') return { host };
    if (!tail.startsWith(':')) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `MongoDB URI 中的主机端口格式非法: ${entry}`,
          `Invalid host:port syntax in MongoDB URI: ${entry}`,
        ),
      );
    }
    return {
      host,
      port: parsePortPart(tail.slice(1), scheme, locale),
    };
  }

  const colonIdx = entry.lastIndexOf(':');
  if (colonIdx === -1) {
    if (!HOST_TOKEN_RE.test(entry)) {
      throw new MigrateError(
        'INVALID_ARGUMENT',
        loc(
          locale,
          `MongoDB URI 包含非法主机名: ${entry}`,
          `Invalid hostname in MongoDB URI: ${entry}`,
        ),
      );
    }
    return { host: entry };
  }
  const host = entry.slice(0, colonIdx);
  const portStr = entry.slice(colonIdx + 1);
  if (!HOST_TOKEN_RE.test(host)) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `MongoDB URI 包含非法主机名: ${host}`,
        `Invalid hostname in MongoDB URI: ${host}`,
      ),
    );
  }
  return { host, port: parsePortPart(portStr, scheme, locale) };
};

const parsePortPart = (
  portStr: string,
  scheme: 'mongodb' | 'mongodb+srv',
  locale?: CoddLocale,
): number => {
  if (scheme === 'mongodb+srv') {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'mongodb+srv:// URI 按规范不允许指定端口号',
        'mongodb+srv:// URIs must not specify a port number',
      ),
    );
  }
  const port = Number(portStr);
  if (
    !/^\d{1,5}$/.test(portStr) ||
    !Number.isInteger(port) ||
    port < 1 ||
    port > 65535
  ) {
    const safePortLabel = /^\d+$/.test(portStr) ? `: '${portStr}'` : '';
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `MongoDB URI 端口号非法${safePortLabel} (须为 1-65535 整数; 请勿在 URI 中内联含未编码特殊字符的密码)`,
        `Invalid port in MongoDB URI${safePortLabel} (must be 1-65535; do not embed passwords with unencoded characters in URI)`,
      ),
    );
  }
  return port;
};

/** 严格解析标准 MongoDB URI, 拦截私有协议 URI 与非法控制字符 */
export const parseMongoUri = (
  rawUri: string,
  locale?: CoddLocale,
): ParsedMongoUri => {
  const trimmed = rawUri.trim();
  if (!trimmed) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(locale, 'MongoDB URI 不能为空', 'MongoDB URI must not be empty'),
    );
  }
  if (/[\0\r\n]/.test(trimmed)) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'MongoDB URI 禁止包含换行或 NUL 控制字符',
        'MongoDB URI must not contain newlines or NUL characters',
      ),
    );
  }
  const propMatch = PROPRIETARY_SCHEME_RE.exec(trimmed);
  if (propMatch !== null) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `不支持私有协议 URI (${propMatch[1]}://); 请将数据库位置 (标准 mongodb:// 或 mongodb+srv://) 与网络通道 (--from-ssh / --to-ssh) 正交拆分`,
        `Proprietary URI scheme (${propMatch[1]}://) is forbidden; separate standard mongodb:// or mongodb+srv:// URI from SSH tunnel flags (--from-ssh / --to-ssh)`,
      ),
    );
  }
  const schemeMatch = VALID_MONGO_SCHEME_RE.exec(trimmed);
  if (schemeMatch === null) {
    const safeRaw = redactMongoUris(
      trimmed.replace(
        /([a-z][a-z0-9+.-]*:\/\/)([^/\s?'"`]+)@/gi,
        '$1[**REDACTED**]@',
      ),
    );
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        `MongoDB URI 必须以 mongodb:// 或 mongodb+srv:// 开头: ${safeRaw}`,
        `MongoDB URI must start with mongodb:// or mongodb+srv://: ${safeRaw}`,
      ),
    );
  }
  const scheme = schemeMatch[1]!.toLowerCase() as 'mongodb' | 'mongodb+srv';
  const rest = trimmed.slice(schemeMatch[0].length);

  const qIdx = rest.indexOf('?');
  const beforeQuery = qIdx === -1 ? rest : rest.slice(0, qIdx);
  const queryPart = qIdx === -1 ? '' : rest.slice(qIdx + 1);
  if (beforeQuery.includes('#') || queryPart.includes('#')) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'MongoDB URI 包含未编码的 # 字符; 用户名/密码请通过环境变量或独立参数传入以自动 URL 编码',
        'MongoDB URI contains unencoded # character; pass credentials via environment variables or separate options for automatic URL encoding',
      ),
    );
  }

  const slashIdx = beforeQuery.indexOf('/');
  const authority =
    slashIdx === -1 ? beforeQuery : beforeQuery.slice(0, slashIdx);
  const pathPart = slashIdx === -1 ? '' : beforeQuery.slice(slashIdx + 1);

  const atIdx = authority.lastIndexOf('@');
  if (
    atIdx === -1 &&
    !authority.startsWith('[') &&
    authority.includes(':') &&
    rest.includes('@')
  ) {
    const afterColon = authority.slice(authority.lastIndexOf(':') + 1);
    if (!/^\d{1,5}$/.test(afterColon) || pathPart.includes('@')) {
      throw new MigrateError(
        'INSECURE_URI',
        loc(
          locale,
          'MongoDB URI 疑似内联了含未编码 / 或 ? 的明文密码; 严禁在 URI 中明文传密, 请改用环境变量 CODD_FROM_PASSWORD / CODD_TO_PASSWORD 或交互无回显输入',
          "MongoDB URI appears to contain an inline password with unencoded '/' or '?'; inline passwords are forbidden — use CODD_FROM_PASSWORD / CODD_TO_PASSWORD or interactive no-echo prompt",
        ),
      );
    }
  }
  const rawUserinfo = atIdx === -1 ? undefined : authority.slice(0, atIdx);
  const hostsPart = atIdx === -1 ? authority : authority.slice(atIdx + 1);
  if (!hostsPart) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'MongoDB URI 缺少主机地址',
        'MongoDB URI is missing host address',
      ),
    );
  }

  const hosts = hostsPart
    .split(',')
    .map((h) => parseHostPortEntry(h, scheme, locale));
  if (scheme === 'mongodb+srv' && hosts.length !== 1) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      loc(
        locale,
        'mongodb+srv:// URI 只能包含单个 SRV 主机名',
        'mongodb+srv:// URI must contain exactly one SRV hostname',
      ),
    );
  }

  let username: string | undefined;
  let hasInlinePassword = false;
  if (rawUserinfo !== undefined) {
    const colonIdx = rawUserinfo.indexOf(':');
    if (colonIdx !== -1) {
      hasInlinePassword = true;
      username = decodeSafe(rawUserinfo.slice(0, colonIdx));
    } else if (rawUserinfo.length > 0) {
      username = decodeSafe(rawUserinfo);
    }
  }

  const defaultDb = pathPart
    ? decodeSafe(pathPart.split('/')[0] ?? '')
    : undefined;
  const params: Record<string, string> = {};
  if (queryPart) {
    const sp = new URLSearchParams(queryPart);
    for (const [k, v] of sp.entries()) {
      params[k] = v;
    }
  }

  const hostsStr = hosts
    .map((h) => (h.port !== undefined ? `${h.host}:${h.port}` : h.host))
    .join(',');
  const authPrefix = rawUserinfo !== undefined ? '[**REDACTED**]@' : '';
  const pathSuffix = defaultDb ? `/${encodeURIComponent(defaultDb)}` : '/';
  const querySuffix = queryPart ? `?${queryPart}` : '';
  const redacted = `${scheme}://${authPrefix}${hostsStr}${pathSuffix}${querySuffix}`;

  return {
    scheme,
    hosts,
    ...(username ? { username } : {}),
    hasInlinePassword,
    ...(defaultDb ? { defaultDb } : {}),
    params,
    redacted,
  };
};

export interface BuildMongoUriOptions {
  parsed: ParsedMongoUri;
  username?: string;
  password?: string;
  authSource?: string;
  authMechanism?: string;
  database?: string;
  overrideHostPort?: { host: string; port: number };
  forceDirectConnection?: boolean;
}

/**
 * 组装内部执行用 MongoDB 连接串:
 * - 用户名与密码强制经 `encodeURIComponent` 编码 (安全处理 `@ : / ? # %`);
 * - 经 SSH 隧道连接时自动改写为单机 `127.0.0.1:<localPort>` 并补齐 `directConnection=true`、移除冲突的 `replicaSet`;
 * - 不强制覆盖 `authMechanism`, 以同时兼容源端 `SCRAM-SHA-1` 与 `SCRAM-SHA-256`。
 */
export const buildMongoConnectionUri = (opts: BuildMongoUriOptions): string => {
  const { parsed } = opts;
  const scheme = opts.overrideHostPort ? 'mongodb' : parsed.scheme;
  const user = opts.username ?? parsed.username;
  const password = opts.password;

  let authPrefix = '';
  if (user !== undefined && user !== '') {
    const encUser = encodeURIComponent(user);
    if (password !== undefined) {
      authPrefix = `${encUser}:${encodeURIComponent(password)}@`;
    } else {
      authPrefix = `${encUser}@`;
    }
  }

  let hostsStr: string;
  if (opts.overrideHostPort) {
    const h = opts.overrideHostPort.host;
    const hostFormatted = h.includes(':') && !h.startsWith('[') ? `[${h}]` : h;
    hostsStr = `${hostFormatted}:${opts.overrideHostPort.port}`;
  } else {
    hostsStr = parsed.hosts
      .map((h) => (h.port !== undefined ? `${h.host}:${h.port}` : h.host))
      .join(',');
  }

  const dbSegment = opts.database ?? parsed.defaultDb ?? '';
  const pathStr = dbSegment ? `/${encodeURIComponent(dbSegment)}` : '/';

  const mergedParams = new URLSearchParams();
  for (const [k, v] of Object.entries(parsed.params)) {
    mergedParams.set(k, v);
  }
  if (opts.authSource !== undefined && opts.authSource !== '') {
    mergedParams.set('authSource', opts.authSource);
  } else if (user && !mergedParams.has('authSource')) {
    mergedParams.set('authSource', dbSegment || parsed.defaultDb || 'admin');
  }
  if (opts.authMechanism !== undefined && opts.authMechanism !== '') {
    mergedParams.set('authMechanism', opts.authMechanism);
  }
  if (opts.forceDirectConnection && scheme === 'mongodb') {
    mergedParams.delete('replicaSet');
    mergedParams.set('directConnection', 'true');
  }

  const query = mergedParams.toString();
  return `${scheme}://${authPrefix}${hostsStr}${pathStr}${query ? `?${query}` : ''}`;
};

/** 构造 `mongodump` / `mongorestore` 的 `0600` 临时 `--config` YAML 内容 (JSON 双引号转义防止特殊字符破坏 YAML) */
export const formatToolConfigYaml = (uri: string): string =>
  `uri: ${JSON.stringify(uri)}\n`;

/** 判断单个主机名是否为本机回环地址 (`127.0.0.1` / `localhost` / `[::1]` / `::1`) */
export const isLoopbackHost = (host: string): boolean => {
  const lower = host.trim().toLowerCase();
  return (
    lower === '127.0.0.1' ||
    lower === 'localhost' ||
    lower === '[::1]' ||
    lower === '::1'
  );
};

/**
 * 结构化重写 MongoDB URI 的主机列表段 (严格只解析 `@` 后的 hosts 段, 绝不误改用户名/密码中的 `localhost`),
 * 完整支持多主机 seedlist 与 IPv6 `[::1]`。
 */
export const rewriteMongoUriHosts = (
  uri: string,
  rewriteEntry: (entry: MongoHostPort) => MongoHostPort,
): string => {
  const schemeMatch = VALID_MONGO_SCHEME_RE.exec(uri);
  if (schemeMatch === null) return uri;
  const schemePrefix = schemeMatch[0];
  const scheme = schemeMatch[1]!.toLowerCase() as 'mongodb' | 'mongodb+srv';
  const rest = uri.slice(schemePrefix.length);

  const qIdx = rest.indexOf('?');
  const slashIdx = rest.indexOf('/');
  let authEnd = rest.length;
  if (slashIdx !== -1 && (qIdx === -1 || slashIdx < qIdx)) authEnd = slashIdx;
  else if (qIdx !== -1) authEnd = qIdx;

  const authority = rest.slice(0, authEnd);
  const tail = rest.slice(authEnd);
  const atIdx = authority.lastIndexOf('@');
  const userPrefix = atIdx === -1 ? '' : authority.slice(0, atIdx + 1);
  const hostsPart = atIdx === -1 ? authority : authority.slice(atIdx + 1);
  if (!hostsPart) return uri;

  const rewritten = hostsPart
    .split(',')
    .map((rawEntry) => {
      const parsedEntry = parseHostPortEntry(rawEntry, scheme);
      const next = rewriteEntry(parsedEntry);
      return next.port !== undefined ? `${next.host}:${next.port}` : next.host;
    })
    .join(',');

  return `${schemePrefix}${userPrefix}${rewritten}${tail}`;
};

/**
 * npm registry 解析、同源鉴权凭据提取与远端版本查询模块:
 * - Registry / 凭据优先级: 显式 `--registry` > 环境变量 (`NPM_CONFIG_REGISTRY`) > 家目录配置 > 官方源;
 *   家目录顺序按 `pm` 严格对齐: `pm === 'bun'` 时 `~/.bunfig.toml` 优先于 `~/.npmrc`,
 *   `pm === undefined` 时 `~/.npmrc` 优先于 `~/.bunfig.toml`, 明确为 `npm / pnpm / yarn / volta`
 *   时只读 `~/.npmrc` (绝不读 `~/.bunfig.toml`), 杜绝查源与装源分裂;
 * - 安全硬底线: 绝不读取当前工作目录 (cwd) 的 `.npmrc` 或 `bunfig.toml`, 防止被不可信目录劫持;
 *   鉴权 token 仅在目标 registry 与配置 host/path 精确匹配时注入 Authorization 头, 且绝不回显。
 */
import { readFileSync } from 'node:fs';

import {
  type Locale,
  resolveSafeHomeDir,
  sanitizeCliText,
  t,
} from '@iyowei/cli-i18n';

import {
  normalizeRegistryUrl as normalizeRegistryUrlInternal,
  parseAuthTokenFromBunfig,
  parseAuthTokenFromNpmrc,
  parseRegistryFromBunfig as parseRegistryFromBunfigInternal,
  parseRegistryFromNpmrc as parseRegistryFromNpmrcInternal,
} from './config-parse.ts';
import { type PackageManager, joinForPath } from './detect.ts';
import { readResponseJsonWithLimit } from './response-read.ts';
import {
  isValidPackageName,
  isValidRegistryUrl,
  isValidTargetSpec,
} from './semver.ts';

/** 归一 registry URL (去掉末尾斜杠) */
export function normalizeRegistryUrl(url: string): string {
  return normalizeRegistryUrlInternal(url);
}

/** 从 ~/.bunfig.toml 解析 [install] / [install.registry] / [install.scopes] 中的 registry */
export function parseRegistryFromBunfig(
  content: string,
  packageName: string,
): string | null {
  return parseRegistryFromBunfigInternal(content, packageName);
}

/** 从 ~/.npmrc 解析 registry (带 scope 优先匹配 @scope:registry) */
export function parseRegistryFromNpmrc(
  content: string,
  packageName: string,
): string | null {
  return parseRegistryFromNpmrcInternal(content, packageName);
}

/** 默认官方 npm registry */
export const DEFAULT_REGISTRY = 'https://registry.npmjs.org';

/** 默认版本查询超时 (毫秒) */
export const DEFAULT_FETCH_TIMEOUT_MS = 10_000;

export interface ResolveRegistryInput {
  packageName: string;
  /** 可选工具短名 (如 codd / create-clis / fan / sweep, 用于匹配 <TOOL>_REGISTRY) */
  toolName?: string;
  flagRegistry?: string;
  pm?: PackageManager;
  env?: NodeJS.ProcessEnv;
  homeDir?: string;
  readText?: (path: string) => string | null;
}

export interface ResolveRegistryAuthInput {
  packageName: string;
  registry: string;
  pm?: PackageManager;
  env?: NodeJS.ProcessEnv;
  homeDir?: string;
  readText?: (path: string) => string | null;
}

/** 轻量 fetch 函数签名 (兼容标准全局 fetch 与无 preconnect 字段的测试替身) */
export type FetchLike = (
  input: string | URL,
  init?: RequestInit,
) => Promise<Response>;

export interface FetchVersionInput {
  packageName: string;
  registry: string;
  tag?: string;
  timeoutMs?: number;
  fetchFn?: FetchLike;
  /** 可选同源 Bearer token (仅写入请求头, 绝不记录到日志或异常消息) */
  authToken?: string;
  locale?: Locale;
}

export type FetchVersionResult =
  | { ok: true; version: string; registry: string }
  | {
      ok: false;
      code: 'not-found' | 'auth' | 'network' | 'http' | 'invalid-response';
      message: string;
      status?: number;
    };

/** 安全读文本文件 (不存在或不可读返回 null) */
function defaultReadText(path: string): string | null {
  try {
    return readFileSync(path, 'utf8');
  } catch {
    return null;
  }
}

/**
 * 推导本次查询应使用的 registry URL (仅查显式参数、环境变量与用户家目录配置)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  { packageName: "@iyowei/codd-cli", flagRegistry?, pm: "bun", env, homeDir }
 * 步骤 1: flagRegistry 合法 -> 立即返回; 否则检查 NPM_CONFIG_REGISTRY / npm_config_registry
 * 步骤 2: pm === 'bun' 先查 ~/.bunfig.toml; 再查 ~/.npmrc; 仅 pm === undefined 时再回退 ~/.bunfig.toml
 * 步骤 3: 均未命中则回退 DEFAULT_REGISTRY ("https://registry.npmjs.org")
 * Output: 去除末尾斜杠的规范 registry URL
 * ```
 */
function deriveToolEnvPrefix(packageName: string, toolName?: string): string {
  const raw =
    toolName !== undefined && toolName.trim() !== ''
      ? toolName.trim()
      : packageName.replace(/^@[^/]+\//, '').replace(/-cli$/, '');
  return raw.toUpperCase().replace(/[^A-Z0-9]+/g, '_');
}

export function resolveRegistry(input: ResolveRegistryInput): string {
  if (
    input.flagRegistry !== undefined &&
    isValidRegistryUrl(input.flagRegistry)
  ) {
    return normalizeRegistryUrl(input.flagRegistry);
  }
  const env = input.env ?? process.env;
  const toolPrefix = deriveToolEnvPrefix(input.packageName, input.toolName);
  const envCandidates = [
    toolPrefix !== '' ? env[`${toolPrefix}_REGISTRY`] : undefined,
    env.CLIS_REGISTRY,
    env.NPM_CONFIG_REGISTRY,
    env.npm_config_registry,
  ];
  for (const cand of envCandidates) {
    const trimmed = cand?.trim();
    if (
      trimmed !== undefined &&
      trimmed !== '' &&
      isValidRegistryUrl(trimmed)
    ) {
      return normalizeRegistryUrl(trimmed);
    }
  }

  const home = resolveSafeHomeDir({ homedir: input.homeDir, env });
  if (home === '') return DEFAULT_REGISTRY;
  const readText = input.readText ?? defaultReadText;

  if (input.pm === 'bun') {
    const bunfig = readText(joinForPath(home, '.bunfig.toml'));
    if (bunfig !== null) {
      const found = parseRegistryFromBunfig(bunfig, input.packageName);
      if (found !== null) return normalizeRegistryUrl(found);
    }
  }

  const npmrc = readText(joinForPath(home, '.npmrc'));
  if (npmrc !== null) {
    const found = parseRegistryFromNpmrc(npmrc, input.packageName);
    if (found !== null) return normalizeRegistryUrl(found);
  }

  // 仅当未确定包管理器时允许回退 ~/.bunfig.toml; 明确 npm/pnpm/yarn/volta 绝不读 bunfig
  if (input.pm === undefined) {
    const bunfig = readText(joinForPath(home, '.bunfig.toml'));
    if (bunfig !== null) {
      const found = parseRegistryFromBunfig(bunfig, input.packageName);
      if (found !== null) return normalizeRegistryUrl(found);
    }
  }

  return DEFAULT_REGISTRY;
}

/**
 * 为指定目标 registry 解析同源同路径鉴权 token (仅从用户家目录配置读取, 严格对齐 pm 规则)。
 * 未配置、不匹配或环境变量缺失时返回 undefined。
 */
export function resolveRegistryAuthToken(
  input: ResolveRegistryAuthInput,
): string | undefined {
  if (!isValidRegistryUrl(input.registry)) return undefined;
  const env = input.env ?? process.env;
  const home = resolveSafeHomeDir({ homedir: input.homeDir, env });
  if (home === '') return undefined;
  const readText = input.readText ?? defaultReadText;
  const base = normalizeRegistryUrl(input.registry);

  if (input.pm === 'bun') {
    const bunfig = readText(joinForPath(home, '.bunfig.toml'));
    if (bunfig !== null) {
      const token = parseAuthTokenFromBunfig(
        bunfig,
        base,
        input.packageName,
        env,
      );
      if (token !== null) return token;
    }
  }

  const npmrc = readText(joinForPath(home, '.npmrc'));
  if (npmrc !== null) {
    const token = parseAuthTokenFromNpmrc(npmrc, base, env);
    if (token !== null) return token;
  }

  if (input.pm === undefined) {
    const bunfig = readText(joinForPath(home, '.bunfig.toml'));
    if (bunfig !== null) {
      const token = parseAuthTokenFromBunfig(
        bunfig,
        base,
        input.packageName,
        env,
      );
      if (token !== null) return token;
    }
  }

  return undefined;
}

const MAX_SAFE_REDIRECTS = 5;
const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);
/** 校验 tarball URL 是否合法且未相对 registry 发生 HTTPS -> HTTP 降级 */
export function isAllowedTarballUrl(
  rawUrl: string,
  registryBase?: string,
): boolean {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
      return false;
    }
    if (registryBase !== undefined) {
      const regProto = new URL(registryBase).protocol;
      if (regProto === 'https:' && parsed.protocol !== 'https:') {
        return false;
      }
    }
    return true;
  } catch {
    return false;
  }
}

/** 逐跳手动跟随 HTTP 重定向: 严禁 HTTPS -> HTTP 降级 (含中间跳), 跨源跳自动剥离 Authorization */
export async function fetchWithoutHttpsDowngrade(
  initialUrl: string,
  init: {
    headers?: Record<string, string>;
    signal?: AbortSignal;
    fetchFn?: FetchLike;
  },
): Promise<Response> {
  const fetchFn = init.fetchFn ?? fetch;
  const parsedInit = new URL(initialUrl);
  const initialOrigin = parsedInit.origin;
  let requireHttps = parsedInit.protocol === 'https:';
  let currentUrl = initialUrl;

  for (let hop = 0; hop <= MAX_SAFE_REDIRECTS; hop += 1) {
    const headers: Record<string, string> = { ...init.headers };
    if (new URL(currentUrl).origin !== initialOrigin) {
      for (const key of Object.keys(headers)) {
        if (key.toLowerCase() === 'authorization') delete headers[key];
      }
    }
    const response = await fetchFn(currentUrl, {
      headers,
      redirect: 'manual',
      signal: init.signal,
    });
    if (
      requireHttps &&
      typeof response.url === 'string' &&
      response.url !== ''
    ) {
      let finalProto = '';
      try {
        finalProto = new URL(response.url).protocol;
      } catch {
        finalProto = '';
      }
      if (finalProto !== '' && finalProto !== 'https:') {
        await response.body?.cancel().catch(() => {});
        throw new Error(
          `Refused HTTPS downgrade redirect (${initialUrl} -> ${response.url})`,
        );
      }
    }
    if (!REDIRECT_STATUSES.has(response.status)) {
      return response;
    }
    const location = response.headers.get('location');
    await response.body?.cancel().catch(() => {});
    if (location === null || location.trim() === '') {
      return response;
    }
    if (hop === MAX_SAFE_REDIRECTS) {
      throw new Error(`Too many redirects (${MAX_SAFE_REDIRECTS})`);
    }
    let nextUrl: URL;
    try {
      nextUrl = new URL(location, currentUrl);
    } catch {
      throw new Error(`Invalid redirect location: ${location}`);
    }
    if (nextUrl.protocol !== 'https:' && nextUrl.protocol !== 'http:') {
      throw new Error(
        `Refused redirect to unsupported protocol: ${nextUrl.protocol}`,
      );
    }
    if (requireHttps && nextUrl.protocol !== 'https:') {
      throw new Error(
        `Refused HTTPS downgrade redirect (${currentUrl} -> ${nextUrl.href})`,
      );
    }
    if (nextUrl.protocol === 'https:') requireHttps = true;
    currentUrl = nextUrl.href;
  }
  throw new Error(`Too many redirects (${MAX_SAFE_REDIRECTS})`);
}

/** 清理错误文本中的控制字符并防御性脱敏 token (防止远端响应或凭据泄漏到终端) */
export function cleanMessage(raw: string, secret?: string): string {
  const redacted =
    secret !== undefined && secret !== ''
      ? raw.replaceAll(secret, '[REDACTED]')
      : raw;
  return sanitizeCliText(redacted);
}

/**
 * 向 registry 查询指定包最新 dist-tag 的版本号。
 *
 * ### 数据流转示例
 * ```text
 * Input:  { packageName: "@iyowei/codd-cli", registry: "https://registry.npmjs.org", tag: "latest", authToken? }
 * 步骤 1: 校验 packageName / tag / registry 白名单; 若 authToken 合法则附 Authorization: Bearer 头
 * 步骤 2: GET <base>/<encodedPkg>/<encodedTag> (带 AbortSignal.timeout(10s)), 错误消息脱敏 authToken
 * 步骤 3: 按状态码分类: 401/403 -> auth, 404 -> not-found, 非 2xx -> http; 2xx 解析 JSON 并校验 version
 * Output: { ok: true, version, registry } 或 { ok: false, code, message, status? }
 * ```
 */
export async function fetchLatestVersion(
  input: FetchVersionInput,
): Promise<FetchVersionResult> {
  const locale = input.locale ?? 'zh';
  const tag = input.tag ?? 'latest';
  if (!isValidPackageName(input.packageName)) {
    return {
      ok: false,
      code: 'invalid-response',
      message: t(
        locale,
        `非法包名: ${cleanMessage(input.packageName)}`,
        `Invalid package name: ${cleanMessage(input.packageName)}`,
      ),
    };
  }
  if (!isValidTargetSpec(tag) || !isValidRegistryUrl(input.registry)) {
    return {
      ok: false,
      code: 'invalid-response',
      message: t(
        locale,
        '非法的 registry 地址或版本标签',
        'Invalid registry URL or dist-tag',
      ),
    };
  }

  const base = normalizeRegistryUrl(input.registry);
  const url = `${base}/${encodeURIComponent(input.packageName)}/${encodeURIComponent(tag)}`;
  const fetchFn = input.fetchFn ?? fetch;
  const timeoutMs = input.timeoutMs ?? DEFAULT_FETCH_TIMEOUT_MS;
  const authToken =
    typeof input.authToken === 'string' &&
    input.authToken.trim() !== '' &&
    !/[\s\p{Cc}]/u.test(input.authToken)
      ? input.authToken.trim()
      : undefined;

  const headers: Record<string, string> = {
    accept: 'application/vnd.npm.install-v1+json, application/json',
  };
  if (authToken !== undefined) {
    headers.authorization = `Bearer ${authToken}`;
  }

  let response: Response;
  try {
    response = await fetchWithoutHttpsDowngrade(url, {
      headers,
      signal: AbortSignal.timeout(timeoutMs),
      fetchFn,
    });
  } catch (error) {
    const detail =
      error instanceof Error ? cleanMessage(error.message, authToken) : '';
    return {
      ok: false,
      code: 'network',
      message:
        detail === ''
          ? t(
              locale,
              `无法连接包注册表 (${base})`,
              `Cannot reach registry (${base})`,
            )
          : t(
              locale,
              `无法连接包注册表 (${base}): ${detail}`,
              `Cannot reach registry (${base}): ${detail}`,
            ),
    };
  }

  if (response.status === 401 || response.status === 403) {
    await response.body?.cancel().catch(() => {});
    return {
      ok: false,
      code: 'auth',
      status: response.status,
      message: t(
        locale,
        `访问包注册表 ${base} 鉴权失败 (HTTP ${response.status}), 请检查 ~/.npmrc / ~/.bunfig.toml 认证凭据或登录状态`,
        `Authentication failed for ${base} (HTTP ${response.status}); check credentials in ~/.npmrc or ~/.bunfig.toml`,
      ),
    };
  }
  if (response.status === 404) {
    await response.body?.cancel().catch(() => {});
    return {
      ok: false,
      code: 'not-found',
      status: 404,
      message: t(
        locale,
        `${input.packageName} 尚未在 ${base} 发布 (HTTP 404)`,
        `${input.packageName} is not published on ${base} (HTTP 404)`,
      ),
    };
  }
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    return {
      ok: false,
      code: 'http',
      status: response.status,
      message: t(
        locale,
        `包注册表返回异常状态 HTTP ${response.status} (${base})`,
        `Registry returned HTTP ${response.status} (${base})`,
      ),
    };
  }

  const bodyRead = await readResponseJsonWithLimit(response);
  if (!bodyRead.ok) {
    return {
      ok: false,
      code: 'invalid-response',
      message:
        bodyRead.reason === 'over-limit'
          ? t(
              locale,
              `包注册表元数据超过安全上限 (${base})`,
              `Registry metadata exceeds safety limit (${base})`,
            )
          : t(
              locale,
              `包注册表返回的内容不是合法 JSON (${base})`,
              `Registry returned invalid JSON (${base})`,
            ),
    };
  }
  const body: unknown = bodyRead.value;

  const version =
    typeof body === 'object' && body !== null && !Array.isArray(body)
      ? (body as { version?: unknown }).version
      : undefined;
  if (typeof version !== 'string' || !isValidTargetSpec(version)) {
    return {
      ok: false,
      code: 'invalid-response',
      message: t(
        locale,
        `包注册表响应缺少合法 version 字段 (${base})`,
        `Registry response is missing a valid version field (${base})`,
      ),
    };
  }

  return { ok: true, version, registry: base };
}

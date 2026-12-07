/**
 * Homebrew npm 拉取器防重定向降级 HTTP 封装:
 * 强制使用 `redirect: 'manual'`, 最多追踪 5 跳, 仅允许 `http:`/`https:`,
 * 且起始地址或任一跳命中 `https:` 后严禁降级跳转至明文 `http:`。
 */
import { timingSafeEqual } from 'node:crypto';

export type FetchLike = (
  input: string | URL,
  init?: RequestInit,
) => Promise<Response>;

const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);
const MAX_REDIRECT_HOPS = 5;

export async function fetchWithRedirectGuard(
  initialUrl: string,
  init: Omit<RequestInit, 'redirect'>,
  fetchFn: FetchLike,
): Promise<
  | { ok: true; response: Response }
  | { ok: false; transient: boolean; message: string }
> {
  let current = initialUrl;
  let seenHttps = false;
  for (let hop = 0; hop <= MAX_REDIRECT_HOPS; hop += 1) {
    let parsed: URL;
    try {
      parsed = new URL(current);
    } catch {
      return { ok: false, transient: false, message: `非法 URL (${current})` };
    }
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return {
        ok: false,
        transient: false,
        message: `拒绝非 HTTP(S) 协议地址 (${current})`,
      };
    }
    if (parsed.protocol === 'https:') {
      seenHttps = true;
    } else if (seenHttps) {
      return {
        ok: false,
        transient: false,
        message: `拒绝从 HTTPS 重定向降级至明文 HTTP (${current})`,
      };
    }
    let res: Response;
    try {
      res = await fetchFn(current, { ...init, redirect: 'manual' });
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      return {
        ok: false,
        transient: true,
        message: `请求 ${current} 异常: ${msg}`,
      };
    }
    if (!REDIRECT_STATUSES.has(res.status)) return { ok: true, response: res };
    const loc = res.headers.get('location')?.trim() ?? '';
    if (loc === '') {
      return {
        ok: false,
        transient: false,
        message: `重定向响应 (HTTP ${res.status}) 缺少 Location 头 (${current})`,
      };
    }
    try {
      current = new URL(loc, parsed).toString();
    } catch {
      return {
        ok: false,
        transient: false,
        message: `重定向 Location 非法 (${loc})`,
      };
    }
  }
  return {
    ok: false,
    transient: false,
    message: `超过最大重定向次数 (${MAX_REDIRECT_HOPS}): ${initialUrl}`,
  };
}

/** 判定 HTTP 状态码是否属于可重试的瞬态传播/网关延迟 */
export function isTransientHttpStatus(status: number): boolean {
  return status === 404 || status === 408 || status === 429 || status >= 500;
}

/** 为 `.tgz` 重试请求附加缓存穿透查询参数, 绕过边缘 CDN 的 404 负缓存 */
export function appendCacheBuster(rawUrl: string, tag: string): string {
  const url = new URL(rawUrl);
  url.searchParams.set('_cb', tag);
  return url.toString();
}

export interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: string;
}

/** 解析基础 SemVer 版本串 (可选 v 前缀、预发布与构建元信息) */
export function parseSemverBasic(raw: string): ParsedSemver | null {
  const m =
    /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(
      raw.trim(),
    );
  if (m === null) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    prerelease: m[4] ?? '',
  };
}

/** 比较两个 SemVer 版本 (-1: a < b, 0: a == b, 1: a > b, null: 任一非法) */
export function compareSemverVersion(a: string, b: string): -1 | 0 | 1 | null {
  const pa = parseSemverBasic(a);
  const pb = parseSemverBasic(b);
  if (pa === null || pb === null) return null;
  for (const [x, y] of [
    [pa.major, pb.major],
    [pa.minor, pb.minor],
    [pa.patch, pb.patch],
  ] as const) {
    if (x !== y) return x < y ? -1 : 1;
  }
  if (pa.prerelease === pb.prerelease) return 0;
  if (pa.prerelease === '') return 1;
  if (pb.prerelease === '') return -1;
  return pa.prerelease < pb.prerelease ? -1 : 1;
}

/** 判断 `actual` 是否大于等于 `expected` */
export function isVersionAtLeast(actual: string, expected: string): boolean {
  if (actual.trim() === expected.trim()) return true;
  const cmp = compareSemverVersion(actual, expected);
  return cmp !== null && cmp >= 0;
}

const SAFE_GITHUB_REPO_RE = /^[a-z0-9][a-z0-9._-]*\/[a-z0-9][a-z0-9._-]*$/i;

/** 校验 `owner/repo` 格式且不含点段穿越 */
export function assertSafeGithubRepo(repo: string, label: string): string {
  const cleaned = repo.trim();
  if (
    !SAFE_GITHUB_REPO_RE.test(cleaned) ||
    cleaned.split('/').some((seg) => seg === '.' || seg === '..')
  ) {
    throw new Error(`非法 ${label} 参数: "${repo}"`);
  }
  return cleaned;
}

/** 校验 `http(s)://` 注册表 URL */
export function assertHttpUrl(raw: string, label: string): string {
  const cleaned = raw.trim().replace(/\/+$/, '');
  if (!/^https?:\/\/\S+$/i.test(cleaned) || /[\0\r\n]/.test(cleaned)) {
    throw new Error(`非法 ${label} 参数: "${raw}"`);
  }
  return cleaned;
}

/** 将文本中出现的任意非空密钥脱敏为 `***` */
export function maskSecrets(
  text: string,
  secrets: readonly (string | undefined)[],
): string {
  let out = text;
  for (const raw of secrets) {
    const token = raw?.trim();
    if (token !== undefined && token !== '') out = out.replaceAll(token, '***');
  }
  return out;
}

/** 校验可选的 `sha256:<64hex>` 摘要 (恒定时间比对) */
export function verifyOptionalSha256Digest(
  actualHex: string,
  digest: string | undefined,
  label: string,
): void {
  if (digest === undefined) return;
  const match = /^sha256:([a-f0-9]{64})$/i.exec(digest.trim());
  if (match === null) return;
  const expected = Buffer.from(match[1]!.toLowerCase(), 'hex');
  const actual = Buffer.from(actualHex.toLowerCase(), 'hex');
  if (expected.length !== actual.length || !timingSafeEqual(expected, actual)) {
    throw new Error(`${label} SHA-256 摘要与 GitHub Release digest 不匹配`);
  }
}

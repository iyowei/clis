/**
 * Homebrew npm 拉取器防重定向降级 HTTP 封装:
 * 强制使用 `redirect: 'manual'`, 最多追踪 5 跳, 仅允许 `http:`/`https:`,
 * 且起始地址或任一跳命中 `https:` 后严禁降级跳转至明文 `http:`。
 */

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

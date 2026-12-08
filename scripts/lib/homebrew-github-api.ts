/**
 * GitHub Release API 底层访问 (查询 Release、下载验真与上传离线捆绑包资产)。
 * `Authorization` 凭据仅发往 `api.github.com` / `uploads.github.com`, 绝不随资产下载重定向外泄,
 * 所有错误文本统一脱敏 `GITHUB_TOKEN`。
 */
import { computeSha256Hex } from './homebrew-formula-core.ts';
import {
  type FetchLike,
  assertSafeGithubRepo,
  fetchWithRedirectGuard,
  isTransientHttpStatus,
  maskSecrets,
  verifyOptionalSha256Digest,
} from './homebrew-http.ts';

const GITHUB_API_BASE = 'https://api.github.com';
const GITHUB_API_VERSION = '2022-11-28';
const GITHUB_USER_AGENT = 'iyowei-clis-homebrew-sync';
export const DEFAULT_RELEASE_WAIT_TIMEOUT_MS = 60_000;
export const DEFAULT_RELEASE_RETRY_INTERVAL_MS = 5_000;
const ASSET_TRANSFER_TIMEOUT_MS = 120_000;
const ASSET_DOWNLOAD_MAX_ATTEMPTS = 3;
const ASSET_DOWNLOAD_RETRY_MS = 3_000;

export interface GithubReleaseAsset {
  id: number;
  name: string;
  state: string;
  size: number;
  browserDownloadUrl: string;
  digest?: string;
}

export interface GithubReleaseRecord {
  id: number;
  tagName: string;
  uploadUrl: string;
  assets: GithubReleaseAsset[];
}

export const defaultSleep = (ms: number): Promise<void> =>
  new Promise((r) => setTimeout(r, ms));

const maskSecret = (text: string, token?: string): string =>
  maskSecrets(text, [token]);

async function fetchMasked(
  fetchFn: FetchLike,
  url: string,
  init: RequestInit,
  label: string,
  token: string,
): Promise<Response> {
  try {
    return await fetchFn(url, init);
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    throw new Error(maskSecret(`${label}: ${msg}`, token));
  }
}

function buildGithubApiHeaders(
  token?: string,
  contentType?: string,
): Record<string, string> {
  const headers: Record<string, string> = {
    Accept: 'application/vnd.github+json',
    'X-GitHub-Api-Version': GITHUB_API_VERSION,
    'User-Agent': GITHUB_USER_AGENT,
  };
  if (contentType !== undefined) headers['Content-Type'] = contentType;
  const cleaned = token?.trim();
  if (cleaned !== undefined && cleaned !== '') {
    headers.Authorization = `Bearer ${cleaned}`;
  }
  return headers;
}

function parseAssetJson(raw: unknown): GithubReleaseAsset | null {
  if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
    return null;
  }
  const r = raw as Record<string, unknown>;
  if (
    typeof r.id !== 'number' ||
    typeof r.name !== 'string' ||
    typeof r.browser_download_url !== 'string'
  ) {
    return null;
  }
  return {
    id: r.id,
    name: r.name,
    state: typeof r.state === 'string' ? r.state : 'uploaded',
    size: typeof r.size === 'number' ? r.size : 0,
    browserDownloadUrl: r.browser_download_url,
    ...(typeof r.digest === 'string' && r.digest.trim() !== ''
      ? { digest: r.digest.trim() }
      : {}),
  };
}

/** 按 tag 查询 GitHub Release (支持短暂 404/5xx 重试; 预览模式下可返回 null) */
export async function fetchGithubReleaseByTag(input: {
  repo: string;
  tag: string;
  token?: string;
  requireExists: boolean;
  waitTimeoutMs: number;
  retryIntervalMs: number;
  fetchTimeoutMs: number;
  fetchFn: FetchLike;
  sleepFn: (ms: number) => Promise<void>;
  nowFn: () => number;
  logFn: (line: string) => void;
}): Promise<GithubReleaseRecord | null> {
  const repo = assertSafeGithubRepo(input.repo, '--release-repo');
  const url = `${GITHUB_API_BASE}/repos/${repo}/releases/tags/${encodeURIComponent(input.tag)}`;
  const deadline = input.nowFn() + Math.max(0, input.waitTimeoutMs);
  let attempt = 0;

  while (true) {
    attempt += 1;
    const guarded = await fetchWithRedirectGuard(
      url,
      {
        headers: buildGithubApiHeaders(input.token),
        signal: AbortSignal.timeout(input.fetchTimeoutMs),
      },
      input.fetchFn,
    );
    let waitReason = '';
    if (guarded.ok) {
      const res = guarded.response;
      if (res.ok) {
        const json = (await res.json()) as {
          id?: unknown;
          tag_name?: unknown;
          upload_url?: unknown;
          assets?: unknown;
        };
        if (
          typeof json.id !== 'number' ||
          typeof json.upload_url !== 'string'
        ) {
          throw new Error(
            `GitHub Release 元数据格式无效 (${repo}@${input.tag})`,
          );
        }
        const rawAssets = Array.isArray(json.assets) ? json.assets : [];
        const assets = rawAssets
          .map(parseAssetJson)
          .filter((a): a is GithubReleaseAsset => a !== null);
        return {
          id: json.id,
          tagName:
            typeof json.tag_name === 'string' ? json.tag_name : input.tag,
          uploadUrl: json.upload_url,
          assets,
        };
      }
      if (res.status === 404 && !input.requireExists) return null;
      if (!isTransientHttpStatus(res.status)) {
        throw new Error(
          maskSecret(
            `查询 GitHub Release ${repo}@${input.tag} 失败 (HTTP ${res.status})`,
            input.token,
          ),
        );
      }
      waitReason = `GitHub Release ${repo}@${input.tag} 暂不可见 (HTTP ${res.status})`;
    } else {
      if (!guarded.transient) {
        throw new Error(maskSecret(guarded.message, input.token));
      }
      waitReason = maskSecret(guarded.message, input.token);
    }

    const remaining = deadline - input.nowFn();
    if (remaining <= 0) {
      if (!input.requireExists) return null;
      throw new Error(
        `等待 GitHub Release ${repo}@${input.tag} 可见超时 (${attempt} 次): ${waitReason}`,
      );
    }
    const pauseMs = Math.min(input.retryIntervalMs, remaining);
    input.logFn(
      `⏳ ${waitReason} — ${Math.max(1, Math.ceil(pauseMs / 1000))}s 后重试...`,
    );
    await input.sleepFn(pauseMs);
  }
}

/** 下载已挂载的 GitHub Release 资产 (不附 Authorization 头、含瞬态重试) 并校验体积、gzip 头与 SHA-256 */
export async function downloadAndVerifyReleaseAsset(input: {
  asset: GithubReleaseAsset;
  fetchTimeoutMs: number;
  fetchFn: FetchLike;
  sleepFn?: (ms: number) => Promise<void>;
  maxAttempts?: number;
  retryDelayMs?: number;
}): Promise<{ url: string; sha256: string; size: number }> {
  const url = input.asset.browserDownloadUrl.trim();
  if (!/^https:\/\//i.test(url)) {
    throw new Error(`拒绝非 HTTPS 的 GitHub Release 资产地址: "${url}"`);
  }
  const timeoutMs = Math.max(input.fetchTimeoutMs, ASSET_TRANSFER_TIMEOUT_MS);
  const maxAttempts = Math.max(
    1,
    input.maxAttempts ?? ASSET_DOWNLOAD_MAX_ATTEMPTS,
  );
  const retryDelayMs = Math.max(
    0,
    input.retryDelayMs ?? ASSET_DOWNLOAD_RETRY_MS,
  );
  const sleepFn = input.sleepFn ?? defaultSleep;

  let lastErr = '';
  for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
    const guarded = await fetchWithRedirectGuard(
      url,
      {
        headers: { 'User-Agent': GITHUB_USER_AGENT },
        signal: AbortSignal.timeout(timeoutMs),
      },
      input.fetchFn,
    );
    if (guarded.ok && guarded.response.ok) {
      const bytes = new Uint8Array(await guarded.response.arrayBuffer());
      if (input.asset.size > 0 && bytes.byteLength !== input.asset.size) {
        throw new Error(
          `Release 资产 ${input.asset.name} 下载体积不匹配 (期望 ${input.asset.size}, 实际 ${bytes.byteLength})`,
        );
      }
      if (bytes.byteLength < 2 || bytes[0] !== 0x1f || bytes[1] !== 0x8b) {
        throw new Error(
          `Release 资产 ${input.asset.name} 不是合法 gzip 压缩包`,
        );
      }
      const sha256 = computeSha256Hex(bytes);
      verifyOptionalSha256Digest(sha256, input.asset.digest, input.asset.name);
      return { url, sha256, size: bytes.byteLength };
    }
    const transient = guarded.ok
      ? isTransientHttpStatus(guarded.response.status)
      : guarded.transient;
    lastErr = guarded.ok
      ? `下载 Release 资产 ${input.asset.name} 失败 (HTTP ${guarded.response.status})`
      : `下载 Release 资产 ${input.asset.name} 失败: ${guarded.message}`;
    if (!transient || attempt >= maxAttempts) break;
    if (retryDelayMs > 0) await sleepFn(retryDelayMs * attempt);
  }
  throw new Error(lastErr);
}

/** 将离线捆绑包上传至 GitHub Release (`uploads.github.com`), 如有残缺 starter 资产先清理 */
export async function uploadGithubReleaseAsset(input: {
  repo: string;
  release: GithubReleaseRecord;
  assetName: string;
  tarGzBytes: Uint8Array;
  expectedSha256: string;
  token: string;
  fetchTimeoutMs: number;
  fetchFn: FetchLike;
}): Promise<{ url: string; sha256: string }> {
  const repo = assertSafeGithubRepo(input.repo, '--release-repo');
  const token = input.token.trim();
  if (token === '') {
    throw new Error(
      `上传离线捆绑包 ${input.assetName} 需要 GITHUB_TOKEN (contents: write 权限)`,
    );
  }

  for (const stale of input.release.assets) {
    if (stale.name !== input.assetName || stale.state === 'uploaded') continue;
    const delUrl = `${GITHUB_API_BASE}/repos/${repo}/releases/assets/${stale.id}`;
    const label = `清理残缺 Release 资产 ${input.assetName} (#${stale.id}) 失败`;
    const delRes = await fetchMasked(
      input.fetchFn,
      delUrl,
      {
        method: 'DELETE',
        headers: buildGithubApiHeaders(token),
        signal: AbortSignal.timeout(input.fetchTimeoutMs),
      },
      label,
      token,
    );
    if (!delRes.ok && delRes.status !== 404) {
      throw new Error(maskSecret(`${label} (HTTP ${delRes.status})`, token));
    }
  }

  const baseUpload = input.release.uploadUrl.replace(/\{[^}]*\}$/, '');
  let parsedUpload: URL;
  try {
    parsedUpload = new URL(baseUpload);
  } catch {
    throw new Error(`GitHub Release upload_url 非法: "${baseUpload}"`);
  }
  if (
    parsedUpload.protocol !== 'https:' ||
    parsedUpload.hostname !== 'uploads.github.com'
  ) {
    throw new Error(
      `拒绝向非 uploads.github.com 地址发送凭据上传资产: "${parsedUpload.origin}"`,
    );
  }
  parsedUpload.searchParams.set('name', input.assetName);

  const res = await fetchMasked(
    input.fetchFn,
    parsedUpload.toString(),
    {
      method: 'POST',
      headers: buildGithubApiHeaders(token, 'application/gzip'),
      body: input.tarGzBytes,
      redirect: 'manual',
      signal: AbortSignal.timeout(
        Math.max(input.fetchTimeoutMs, ASSET_TRANSFER_TIMEOUT_MS),
      ),
    },
    `上传 Release 资产 ${input.assetName} 异常`,
    token,
  );
  if (!res.ok) {
    const body = maskSecret((await res.text().catch(() => '')).trim(), token);
    throw new Error(
      `上传 Release 资产 ${input.assetName} 失败 (HTTP ${res.status}): ${body}`,
    );
  }
  const uploaded = parseAssetJson(await res.json());
  if (uploaded === null || uploaded.state !== 'uploaded') {
    throw new Error(`GitHub Release 资产 ${input.assetName} 上传返回状态异常`);
  }
  const downloadUrl = uploaded.browserDownloadUrl.trim();
  if (!/^https:\/\//i.test(downloadUrl)) {
    throw new Error(`GitHub Release 资产 ${input.assetName} 返回非 HTTPS 地址`);
  }
  verifyOptionalSha256Digest(
    input.expectedSha256,
    uploaded.digest,
    input.assetName,
  );
  return { url: downloadUrl, sha256: input.expectedSha256 };
}

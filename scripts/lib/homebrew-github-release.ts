/**
 * GitHub Release 离线捆绑包资产查询、验真与上传编排 (`offline-bundle` 模式)。
 *
 * 幂等与安全不变量:
 * - 先执行与零依赖包相同的 npm 新版可见性屏障 (`resolvePublishedVersionMeta`), 锁定版本下限;
 * - 若对应 GitHub Release (`<packageName>@<version>`) 已挂载完整资产 `<formula>-homebrew-<version>.tar.gz`,
 *   直接下载验真 SHA-256 并复用 (避免无关包发版时重复装配/覆盖不可变发布资产);
 * - 资产尚未挂载时, 下载验真 npm `.tgz` -> 装配并纯 JS 审计离线捆绑包 -> 非 dry-run 时经 `GITHUB_TOKEN`
 *   上传至 `uploads.github.com` 并取回权威 `browser_download_url`;
 * - `Authorization` 凭据仅发往 `api.github.com` / `uploads.github.com`, 绝不随资产下载重定向外泄,
 *   所有错误文本统一脱敏 `GITHUB_TOKEN`。
 */
import { timingSafeEqual } from 'node:crypto';

import {
  DEFAULT_RELEASE_REPO,
  type DiscoveredHomebrewCli,
  type HomebrewFormulaSpec,
  buildGithubReleaseAssetUrl,
  buildGithubReleaseTag,
  buildHomebrewBundleAssetName,
  computeSha256Hex,
} from './homebrew-formula-core.ts';
import {
  type FetchLike,
  fetchWithRedirectGuard,
  isTransientHttpStatus,
} from './homebrew-http.ts';
import {
  DEFAULT_FETCH_TIMEOUT_MS,
  type ResolvePublishedOptions,
  buildFormulaSpec,
  downloadPublishedNpmTarball,
  resolvePublishedVersionMeta,
} from './homebrew-npm-fetch.ts';
import {
  type InstallDepsFn,
  assembleOfflineHomebrewBundle,
} from './homebrew-offline-bundle.ts';

const GITHUB_API_BASE = 'https://api.github.com';
const GITHUB_API_VERSION = '2022-11-28';
const GITHUB_USER_AGENT = 'iyowei-clis-homebrew-sync';
const SAFE_REPO_RE = /^[a-z0-9][a-z0-9._-]*\/[a-z0-9][a-z0-9._-]*$/i;
const DEFAULT_RELEASE_WAIT_TIMEOUT_MS = 60_000;
const DEFAULT_RELEASE_RETRY_INTERVAL_MS = 5_000;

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

export interface ResolveOfflineBundleOptions extends ResolvePublishedOptions {
  /** 托管离线捆绑包的 GitHub 仓库 (`owner/repo`, 默认 `iyowei/clis`) */
  releaseRepo?: string;
  /** 用于查询/上传 GitHub Release 资产的 `GITHUB_TOKEN` */
  githubToken?: string;
  /** true 时向 GitHub Release 上传缺失资产; false 时仅预览不写远端 (generate / --dry-run) */
  uploadToRelease?: boolean;
  /** 等待 GitHub Release 可见的最大时长 (毫秒, 默认 60_000) */
  releaseWaitTimeoutMs?: number;
  /** GitHub Release 重试间隔 (毫秒, 默认 5_000) */
  releaseRetryIntervalMs?: number;
  /** 可注入依赖安装器 (供纯离线单测) */
  installDepsFn?: InstallDepsFn;
}

const defaultSleep = (ms: number): Promise<void> =>
  new Promise((resolveTimer) => {
    setTimeout(resolveTimer, ms);
  });

function maskSecret(text: string, token?: string): string {
  const secret = token?.trim();
  return secret ? text.replaceAll(secret, '***') : text;
}

function assertSafeRepo(repo: string): string {
  const cleaned = repo.trim();
  if (
    !SAFE_REPO_RE.test(cleaned) ||
    cleaned.split('/').some((seg) => seg === '.' || seg === '..')
  ) {
    throw new Error(`非法 --release-repo 参数: "${repo}"`);
  }
  return cleaned;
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

function verifyOptionalSha256Digest(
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
  const repo = assertSafeRepo(input.repo);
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

/** 下载已挂载的 GitHub Release 资产 (不附 Authorization 头) 并校验 SHA-256 */
export async function downloadAndVerifyReleaseAsset(input: {
  asset: GithubReleaseAsset;
  fetchTimeoutMs: number;
  fetchFn: FetchLike;
}): Promise<{ url: string; sha256: string; size: number }> {
  const url = input.asset.browserDownloadUrl.trim();
  if (!/^https:\/\//i.test(url)) {
    throw new Error(`拒绝非 HTTPS 的 GitHub Release 资产地址: "${url}"`);
  }
  const guarded = await fetchWithRedirectGuard(
    url,
    {
      headers: { 'User-Agent': GITHUB_USER_AGENT },
      signal: AbortSignal.timeout(input.fetchTimeoutMs),
    },
    input.fetchFn,
  );
  if (!guarded.ok) {
    throw new Error(
      `下载 Release 资产 ${input.asset.name} 失败: ${guarded.message}`,
    );
  }
  if (!guarded.response.ok) {
    throw new Error(
      `下载 Release 资产 ${input.asset.name} 失败 (HTTP ${guarded.response.status})`,
    );
  }
  const bytes = new Uint8Array(await guarded.response.arrayBuffer());
  const sha256 = computeSha256Hex(bytes);
  verifyOptionalSha256Digest(sha256, input.asset.digest, input.asset.name);
  return { url, sha256, size: bytes.byteLength };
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
  const repo = assertSafeRepo(input.repo);
  const token = input.token.trim();
  if (token === '') {
    throw new Error(
      `上传离线捆绑包 ${input.assetName} 需要 GITHUB_TOKEN (contents: write 权限)`,
    );
  }

  for (const stale of input.release.assets) {
    if (stale.name === input.assetName && stale.state !== 'uploaded') {
      const delUrl = `${GITHUB_API_BASE}/repos/${repo}/releases/assets/${stale.id}`;
      await input.fetchFn(delUrl, {
        method: 'DELETE',
        headers: buildGithubApiHeaders(token),
        signal: AbortSignal.timeout(input.fetchTimeoutMs),
      });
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

  const res = await input.fetchFn(parsedUpload.toString(), {
    method: 'POST',
    headers: buildGithubApiHeaders(token, 'application/gzip'),
    body: input.tarGzBytes,
    redirect: 'manual',
    signal: AbortSignal.timeout(Math.max(input.fetchTimeoutMs, 120_000)),
  });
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
  verifyOptionalSha256Digest(
    input.expectedSha256,
    uploaded.digest,
    input.assetName,
  );
  return { url: uploaded.browserDownloadUrl, sha256: input.expectedSha256 };
}

/** 编排 `offline-bundle` CLI 的发布校验、幂等资产复用、离线装配与可选上传 */
export async function resolveOfflineBundleFormulaSpec(
  cli: DiscoveredHomebrewCli,
  options: ResolveOfflineBundleOptions,
): Promise<HomebrewFormulaSpec> {
  const releaseRepo = assertSafeRepo(
    options.releaseRepo ?? DEFAULT_RELEASE_REPO,
  );
  const uploadToRelease = options.uploadToRelease === true;
  const fetchTimeoutMs = options.fetchTimeoutMs ?? DEFAULT_FETCH_TIMEOUT_MS;
  const fetchFn = options.fetchFn ?? (fetch as FetchLike);
  const sleepFn = options.sleepFn ?? defaultSleep;
  const nowFn = options.nowFn ?? Date.now;
  const logFn =
    options.logFn ?? ((line: string) => process.stderr.write(`${line}\n`));

  const meta = await resolvePublishedVersionMeta(cli, options);
  const tag = buildGithubReleaseTag(cli.packageName, meta.version);
  const assetName = buildHomebrewBundleAssetName(cli.formula, meta.version);

  const release = await fetchGithubReleaseByTag({
    repo: releaseRepo,
    tag,
    token: options.githubToken,
    requireExists: uploadToRelease,
    waitTimeoutMs:
      options.releaseWaitTimeoutMs ??
      (uploadToRelease ? DEFAULT_RELEASE_WAIT_TIMEOUT_MS : 0),
    retryIntervalMs:
      options.releaseRetryIntervalMs ?? DEFAULT_RELEASE_RETRY_INTERVAL_MS,
    fetchTimeoutMs,
    fetchFn,
    sleepFn,
    nowFn,
    logFn,
  });

  const existing = release?.assets.find(
    (a) => a.name === assetName && a.state === 'uploaded' && a.size > 0,
  );
  if (existing !== undefined) {
    const verified = await downloadAndVerifyReleaseAsset({
      asset: existing,
      fetchTimeoutMs,
      fetchFn,
    });
    logFn(
      `✓ 复用已有 GitHub Release 离线捆绑包 ${assetName} (${(verified.size / (1024 * 1024)).toFixed(2)} MiB)`,
    );
    return buildFormulaSpec(cli, meta.version, verified.url, verified.sha256);
  }

  const npmTgz = await downloadPublishedNpmTarball(cli, meta, options);
  const bundle = await assembleOfflineHomebrewBundle({
    cli,
    version: meta.version,
    npmTgzBytes: npmTgz.bytes,
    registry: options.registry,
    installDepsFn: options.installDepsFn,
  });
  const mib = (bundle.tarGzBytes.byteLength / (1024 * 1024)).toFixed(2);

  if (uploadToRelease) {
    if (release === null) {
      throw new Error(`未找到 GitHub Release ${releaseRepo}@${tag}`);
    }
    const uploaded = await uploadGithubReleaseAsset({
      repo: releaseRepo,
      release,
      assetName,
      tarGzBytes: bundle.tarGzBytes,
      expectedSha256: bundle.sha256,
      token: options.githubToken ?? '',
      fetchTimeoutMs,
      fetchFn,
    });
    logFn(
      `✓ 已上传纯 JS 离线捆绑包 ${assetName} (${mib} MiB, ${bundle.audit.fileCount} 文件, 0 原生二进制)`,
    );
    return buildFormulaSpec(cli, meta.version, uploaded.url, uploaded.sha256);
  }

  const previewUrl = buildGithubReleaseAssetUrl(
    releaseRepo,
    cli.packageName,
    meta.version,
    cli.formula,
  );
  logFn(
    `[dry-run] 已本地装配离线捆绑包 ${assetName} (${mib} MiB, ${bundle.audit.fileCount} 文件, sha256=${bundle.sha256}, 未上传远端)`,
  );
  return buildFormulaSpec(cli, meta.version, previewUrl, bundle.sha256);
}

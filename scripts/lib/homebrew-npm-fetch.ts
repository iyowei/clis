/**
 * npm 注册表版本可见性屏障与 tarball 完整性拉取器:
 * - 解决 `multi-semantic-release` 刚发完 npm 后 `registry.npmjs.org/<pkg>/latest` 边缘 CDN 缓存
 *   仍返回旧版本、OIDC provenance 异步落库耗时 2~3 分钟、以及元数据刚可见后立即拉取 `.tgz`
 *   撞上 Cloudflare 边缘 404 负缓存的竞态问题;
 * - 以 `main` 上工作区已递增的 `workspaceVersion` 为下限屏障:
 *   1. 请求携带 `Cache-Control: no-cache`, 先查 `/latest`;
 *   2. 若 `/latest` 版本低于 `workspaceVersion` (命中旧 CDN 缓存), 立即直查精确版本 URL
 *      `/<pkg>/<workspaceVersion>` (全新 URL 无旧缓存);
 *   3. 新版元数据一经可见即锁定不再重复轮询元数据; 若此前经历过等待, 首次拉取 `.tgz` 前先短暂
 *      缓冲 (`DEFAULT_TARBALL_SETTLE_MS`), 避开元数据与 tarball 复制的数秒竞态窗口;
 *   4. 若元数据或 `.tgz` 下载遇短暂 404/5xx 复制延迟, 按固定间隔重试至超时上限 (默认 420s);
 *      `.tgz` 重试时附加 `_cb` 缓存穿透查询参数绕过 Cloudflare 边缘 404 负缓存 (写入 Formula
 *      的 `tarballUrl` 始终保持干净原始地址), 超时仍不可见则显式抛错失败, 绝不静默用旧版本误判「已是最新」。
 */
import {
  type DiscoveredHomebrewCli,
  type HomebrewFormulaSpec,
  buildNpmTarballUrl,
  computeSha256Hex,
  verifyTarballIntegrityOrShasum,
} from './homebrew-formula-core.ts';
import {
  type FetchLike,
  appendCacheBuster,
  compareSemverVersion,
  fetchWithRedirectGuard,
  isTransientHttpStatus,
  isVersionAtLeast,
  parseSemverBasic,
} from './homebrew-http.ts';

export { appendCacheBuster, compareSemverVersion, isVersionAtLeast };
export type { FetchLike };

export const DEFAULT_FETCH_TIMEOUT_MS = 20_000;
export const DEFAULT_WAIT_TIMEOUT_MS = 420_000;
export const DEFAULT_RETRY_INTERVAL_MS = 10_000;
export const DEFAULT_TARBALL_SETTLE_MS = 5_000;

export interface ResolvePublishedOptions {
  registry: string;
  /** 强制要求 npm 可见版本 >= cli.workspaceVersion (默认 true, 传 false 等价 --allow-stale) */
  requireWorkspaceVersion?: boolean;
  /** 等待 npm 发布传播的最大时长 (毫秒, 默认 420_000) */
  waitTimeoutMs?: number;
  /** 轮询重试间隔 (毫秒, 默认 10_000) */
  retryIntervalMs?: number;
  /** 元数据由缺失转为可见后首次拉取 `.tgz` 前的缓冲等待 (毫秒, 默认 5_000, 设 0 关闭) */
  tarballSettleMs?: number;
  /** 单次 HTTP 请求超时 (毫秒, 默认 20_000) */
  fetchTimeoutMs?: number;
  /** 可注入依赖 (供纯离线单测) */
  fetchFn?: FetchLike;
  sleepFn?: (ms: number) => Promise<void>;
  nowFn?: () => number;
  logFn?: (line: string) => void;
}

export interface PublishedNpmMeta {
  version: string;
  tarballUrl: string;
  integrity?: string;
  shasum?: string;
  waitedForMeta: boolean;
}

export interface PublishedNpmTarball {
  version: string;
  tarballUrl: string;
  sha256: string;
  bytes: Uint8Array;
}

type VersionMetaResult =
  | {
      ok: true;
      version: string;
      tarballUrl: string;
      integrity?: string;
      shasum?: string;
    }
  | { ok: false; status?: number; transient: boolean; message: string };

/** `resolvePublished*` / `buildFormulaSpec` 接受的最小 CLI 规格 (兼容零依赖旧调用方省略 runtimeDeps/bundleMode) */
export type PublishedFormulaCli = Omit<
  DiscoveredHomebrewCli,
  'runtimeDeps' | 'bundleMode' | 'nativeScopes'
> &
  Partial<
    Pick<DiscoveredHomebrewCli, 'runtimeDeps' | 'bundleMode' | 'nativeScopes'>
  >;

async function fetchVersionMeta(
  cli: PublishedFormulaCli,
  base: string,
  versionOrTag: string,
  fetchFn: FetchLike,
  timeoutMs: number,
): Promise<VersionMetaResult> {
  const url = `${base}/${encodeURIComponent(cli.packageName)}/${encodeURIComponent(versionOrTag)}`;
  const guarded = await fetchWithRedirectGuard(
    url,
    {
      headers: {
        Accept: 'application/json',
        'Cache-Control': 'no-cache',
        Pragma: 'no-cache',
      },
      signal: AbortSignal.timeout(timeoutMs),
    },
    fetchFn,
  );
  if (!guarded.ok) return guarded;
  const res = guarded.response;
  if (!res.ok) {
    return {
      ok: false,
      status: res.status,
      transient: isTransientHttpStatus(res.status),
      message: `查询 ${cli.packageName}@${versionOrTag} 失败 (HTTP ${res.status})`,
    };
  }
  const fail = (message: string, transient = false): VersionMetaResult => ({
    ok: false,
    transient,
    message,
  });
  let meta: {
    version?: unknown;
    dist?: { tarball?: unknown; integrity?: unknown; shasum?: unknown };
  };
  try {
    meta = (await res.json()) as typeof meta;
  } catch {
    return fail(
      `解析 ${cli.packageName}@${versionOrTag} 元数据 JSON 失败`,
      true,
    );
  }
  const version = typeof meta.version === 'string' ? meta.version.trim() : '';
  const tarballUrl =
    typeof meta.dist?.tarball === 'string'
      ? meta.dist.tarball.trim()
      : buildNpmTarballUrl(cli.packageName, version, base);
  if (version === '' || !/^https?:\/\//i.test(tarballUrl)) {
    return fail(`npm 元数据缺少合法 version 或 tarball (${url})`);
  }
  if (/^https:\/\//i.test(base) && !/^https:\/\//i.test(tarballUrl)) {
    return fail(
      `拒绝从 HTTPS 注册表降级至非 HTTPS 的 tarball 地址 (${tarballUrl})`,
    );
  }
  return {
    ok: true,
    version,
    tarballUrl,
    integrity:
      typeof meta.dist?.integrity === 'string'
        ? meta.dist.integrity
        : undefined,
    shasum:
      typeof meta.dist?.shasum === 'string' ? meta.dist.shasum : undefined,
  };
}

/** 构造与 `DiscoveredHomebrewCli` 对应的 `HomebrewFormulaSpec` */
export function buildFormulaSpec(
  cli: PublishedFormulaCli,
  version: string,
  tarballUrl: string,
  sha256: string,
): HomebrewFormulaSpec {
  return {
    formula: cli.formula,
    packageName: cli.packageName,
    version,
    desc: cli.desc,
    homepage: cli.homepage,
    tarballUrl,
    sha256,
    license: cli.license,
    binRel: cli.binRel,
    macosOnly: cli.macosOnly,
    ...(cli.caveats !== undefined ? { caveats: cli.caveats } : {}),
    ...(cli.runtime !== undefined ? { runtime: cli.runtime } : {}),
    testHelpMatch: cli.testHelpMatch,
  };
}

const defaultSleep = (ms: number): Promise<void> =>
  new Promise((resolveTimer) => setTimeout(resolveTimer, ms));

const fetchTarballOnce = (
  requestUrl: string,
  fetchFn: FetchLike,
  timeoutMs: number,
) =>
  fetchWithRedirectGuard(
    requestUrl,
    {
      headers: { 'Cache-Control': 'no-cache', Pragma: 'no-cache' },
      signal: AbortSignal.timeout(timeoutMs),
    },
    fetchFn,
  );

async function downloadVerifiedTarball(
  cli: PublishedFormulaCli,
  meta: Pick<
    PublishedNpmMeta,
    'version' | 'tarballUrl' | 'integrity' | 'shasum'
  >,
  fetchFn: FetchLike,
  timeoutMs: number,
  cacheBustTag?: string,
): Promise<
  | { ok: true; tarball: PublishedNpmTarball }
  | { ok: false; transient: boolean; message: string }
> {
  const useCacheBust = cacheBustTag !== undefined;
  const requestUrl = useCacheBust
    ? appendCacheBuster(meta.tarballUrl, cacheBustTag)
    : meta.tarballUrl;

  let fetched = await fetchTarballOnce(requestUrl, fetchFn, timeoutMs);
  let usedCacheBust = useCacheBust;

  if (
    useCacheBust &&
    fetched.ok &&
    (fetched.response.status === 400 ||
      fetched.response.status === 403 ||
      fetched.response.status === 405)
  ) {
    // 兼容拒绝未知查询参数的自定义镜像源: 自动回退到原始干净 tarball URL
    fetched = await fetchTarballOnce(meta.tarballUrl, fetchFn, timeoutMs);
    usedCacheBust = false;
  }

  const label = `${meta.tarballUrl}${usedCacheBust ? ' [cache-bust]' : ''}`;
  if (!fetched.ok) {
    return {
      ok: false,
      transient: fetched.transient,
      message: `下载 ${label} ${fetched.message}`,
    };
  }
  const dlRes = fetched.response;
  if (!dlRes.ok) {
    return {
      ok: false,
      transient: isTransientHttpStatus(dlRes.status),
      message: `下载 ${label} 失败 (HTTP ${dlRes.status})`,
    };
  }
  const bytes = new Uint8Array(await dlRes.arrayBuffer());
  verifyTarballIntegrityOrShasum(
    bytes,
    meta.integrity,
    meta.shasum,
    `${cli.packageName}@${meta.version}`,
  );
  return {
    ok: true,
    tarball: {
      version: meta.version,
      tarballUrl: meta.tarballUrl,
      sha256: computeSha256Hex(bytes),
      bytes,
    },
  };
}

type MetaProbeResult =
  | { ok: true; meta: Extract<VersionMetaResult, { ok: true }> }
  | { ok: false; hardError?: string; waitReason: string };

async function probePublishedMeta(
  cli: PublishedFormulaCli,
  base: string,
  minVersion: string,
  hasMinVersion: boolean,
  fetchFn: FetchLike,
  fetchTimeoutMs: number,
): Promise<MetaProbeResult> {
  const latest = await fetchVersionMeta(
    cli,
    base,
    'latest',
    fetchFn,
    fetchTimeoutMs,
  );
  if (
    latest.ok &&
    (!hasMinVersion || isVersionAtLeast(latest.version, minVersion))
  ) {
    return { ok: true, meta: latest };
  }
  if (!hasMinVersion) {
    if (!latest.ok && !latest.transient) {
      return { ok: false, hardError: latest.message, waitReason: '' };
    }
    return {
      ok: false,
      waitReason: latest.ok ? '' : latest.message,
    };
  }
  // `/latest` 命中旧 CDN 缓存或短暂异常时, 直查精确版本 URL 绕开 `/latest` 缓存
  const exact = await fetchVersionMeta(
    cli,
    base,
    minVersion,
    fetchFn,
    fetchTimeoutMs,
  );
  if (exact.ok && isVersionAtLeast(exact.version, minVersion)) {
    return { ok: true, meta: exact };
  }
  if (!exact.ok && !exact.transient && !latest.ok && !latest.transient) {
    return { ok: false, hardError: exact.message, waitReason: '' };
  }
  const latestDesc = latest.ok ? `latest=${latest.version}` : latest.message;
  const exactDesc = exact.ok ? `exact=${exact.version}` : exact.message;
  return {
    ok: false,
    waitReason: `${cli.packageName}@>=${minVersion} 尚未在 npm 可见 (${latestDesc}; ${exactDesc})`,
  };
}

interface NormalizedFetchOptions {
  base: string;
  requireWorkspace: boolean;
  waitTimeoutMs: number;
  retryIntervalMs: number;
  tarballSettleMs: number;
  fetchTimeoutMs: number;
  fetchFn: FetchLike;
  sleepFn: (ms: number) => Promise<void>;
  nowFn: () => number;
  logFn: (line: string) => void;
}

function normalizeOptions(
  options: ResolvePublishedOptions,
): NormalizedFetchOptions {
  return {
    base: options.registry.replace(/\/+$/, ''),
    requireWorkspace: options.requireWorkspaceVersion !== false,
    waitTimeoutMs: Math.max(
      0,
      options.waitTimeoutMs ?? DEFAULT_WAIT_TIMEOUT_MS,
    ),
    retryIntervalMs: Math.max(
      1,
      options.retryIntervalMs ?? DEFAULT_RETRY_INTERVAL_MS,
    ),
    tarballSettleMs: Math.max(
      0,
      options.tarballSettleMs ?? DEFAULT_TARBALL_SETTLE_MS,
    ),
    fetchTimeoutMs: options.fetchTimeoutMs ?? DEFAULT_FETCH_TIMEOUT_MS,
    fetchFn: options.fetchFn ?? (fetch as FetchLike),
    sleepFn: options.sleepFn ?? defaultSleep,
    nowFn: options.nowFn ?? Date.now,
    logFn:
      options.logFn ?? ((line: string) => process.stderr.write(`${line}\n`)),
  };
}

async function waitOrThrowRetry(
  opts: NormalizedFetchOptions,
  deadline: number,
  attempt: number,
  waitReason: string,
): Promise<void> {
  const remaining = deadline - opts.nowFn();
  if (remaining <= 0) {
    throw new Error(
      `等待 npm 发布可见超时 (${Math.round(opts.waitTimeoutMs / 1000)}s, 共 ${attempt} 次): ${waitReason}`,
    );
  }
  const pauseMs = Math.min(opts.retryIntervalMs, remaining);
  opts.logFn(
    `⏳ ${waitReason} — 第 ${attempt} 次探测未就绪, ${Math.max(1, Math.ceil(pauseMs / 1000))}s 后重试...`,
  );
  await opts.sleepFn(pauseMs);
}

async function resolveMetaLoop(
  cli: PublishedFormulaCli,
  opts: NormalizedFetchOptions,
  deadline: number,
): Promise<{ meta: PublishedNpmMeta; attempts: number }> {
  const minVersion = cli.workspaceVersion.trim();
  const hasMinVersion =
    opts.requireWorkspace && parseSemverBasic(minVersion) !== null;
  let attempt = 0;
  let waitedForMeta = false;
  while (true) {
    attempt += 1;
    const probe = await probePublishedMeta(
      cli,
      opts.base,
      minVersion,
      hasMinVersion,
      opts.fetchFn,
      opts.fetchTimeoutMs,
    );
    if (probe.ok) {
      return { meta: { ...probe.meta, waitedForMeta }, attempts: attempt };
    }
    if (probe.hardError !== undefined) throw new Error(probe.hardError);
    waitedForMeta = true;
    await waitOrThrowRetry(opts, deadline, attempt, probe.waitReason);
  }
}

async function downloadTarballLoop(
  cli: PublishedFormulaCli,
  meta: PublishedNpmMeta,
  opts: NormalizedFetchOptions,
  deadline: number,
  startAttempt: number,
): Promise<PublishedNpmTarball> {
  const remainingForSettle = deadline - opts.nowFn();
  if (
    meta.waitedForMeta &&
    opts.tarballSettleMs > 0 &&
    remainingForSettle > 0
  ) {
    const settleMs = Math.min(opts.tarballSettleMs, remainingForSettle);
    opts.logFn(
      `⏳ ${cli.packageName}@${meta.version} 元数据刚可见, 等待 ${Math.max(1, Math.ceil(settleMs / 1000))}s 待 npm tarball 复制就绪...`,
    );
    await opts.sleepFn(settleMs);
  }
  let attempt = startAttempt;
  let tarballAttempt = 0;
  while (true) {
    tarballAttempt += 1;
    const tag =
      tarballAttempt > 1 ? `${opts.nowFn()}-${tarballAttempt}` : undefined;
    const dl = await downloadVerifiedTarball(
      cli,
      meta,
      opts.fetchFn,
      opts.fetchTimeoutMs,
      tag,
    );
    if (dl.ok) return dl.tarball;
    if (!dl.transient) throw new Error(dl.message);
    await waitOrThrowRetry(opts, deadline, attempt, dl.message);
    attempt += 1;
  }
}

/** 仅执行 npm 版本可见性屏障探测, 确认满足工作区版本下限后返回已锁定元数据 */
export async function resolvePublishedVersionMeta(
  cli: PublishedFormulaCli,
  options: ResolvePublishedOptions,
): Promise<PublishedNpmMeta> {
  const opts = normalizeOptions(options);
  return (await resolveMetaLoop(cli, opts, opts.nowFn() + opts.waitTimeoutMs))
    .meta;
}

/** 按已锁定 npm 元数据下载并校验 `.tgz` 字节 (含缓冲与 `_cb` 缓存穿透重试) */
export async function downloadPublishedNpmTarball(
  cli: PublishedFormulaCli,
  meta: PublishedNpmMeta,
  options: ResolvePublishedOptions,
): Promise<PublishedNpmTarball> {
  const opts = normalizeOptions(options);
  return await downloadTarballLoop(
    cli,
    meta,
    opts,
    opts.nowFn() + opts.waitTimeoutMs,
    1,
  );
}

/** 拉取已发布版本并确保满足版本可见性屏障与 tarball 完整性校验, 返回原始 `.tgz` 字节 */
export async function resolvePublishedNpmTarball(
  cli: PublishedFormulaCli,
  options: ResolvePublishedOptions,
): Promise<PublishedNpmTarball> {
  const opts = normalizeOptions(options);
  const deadline = opts.nowFn() + opts.waitTimeoutMs;
  const { meta, attempts } = await resolveMetaLoop(cli, opts, deadline);
  return await downloadTarballLoop(cli, meta, opts, deadline, attempts);
}

/** 拉取已发布版本并确保满足版本可见性屏障与 tarball 可下载校验 */
export async function resolvePublishedFormulaSpec(
  cli: PublishedFormulaCli,
  options: ResolvePublishedOptions,
): Promise<HomebrewFormulaSpec> {
  const res = await resolvePublishedNpmTarball(cli, options);
  return buildFormulaSpec(cli, res.version, res.tarballUrl, res.sha256);
}

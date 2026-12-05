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

export const DEFAULT_FETCH_TIMEOUT_MS = 20_000;
export const DEFAULT_WAIT_TIMEOUT_MS = 420_000;
export const DEFAULT_RETRY_INTERVAL_MS = 10_000;
export const DEFAULT_TARBALL_SETTLE_MS = 5_000;

export type FetchLike = (
  input: string | URL,
  init?: RequestInit,
) => Promise<Response>;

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

interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: string;
}

function parseSemverBasic(raw: string): ParsedSemver | null {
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

type VersionMetaResult =
  | {
      ok: true;
      version: string;
      tarballUrl: string;
      integrity?: string;
      shasum?: string;
    }
  | { ok: false; status?: number; transient: boolean; message: string };

function isTransientHttpStatus(status: number): boolean {
  return status === 404 || status === 408 || status === 429 || status >= 500;
}

async function fetchVersionMeta(
  cli: DiscoveredHomebrewCli,
  base: string,
  versionOrTag: string,
  fetchFn: FetchLike,
  timeoutMs: number,
): Promise<VersionMetaResult> {
  const url = `${base}/${encodeURIComponent(cli.packageName)}/${encodeURIComponent(versionOrTag)}`;
  let res: Response;
  try {
    res = await fetchFn(url, {
      headers: {
        Accept: 'application/json',
        'Cache-Control': 'no-cache',
        Pragma: 'no-cache',
      },
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    return { ok: false, transient: true, message: `请求 ${url} 异常: ${msg}` };
  }
  if (!res.ok) {
    return {
      ok: false,
      status: res.status,
      transient: isTransientHttpStatus(res.status),
      message: `查询 ${cli.packageName}@${versionOrTag} 失败 (HTTP ${res.status})`,
    };
  }
  let meta: {
    version?: unknown;
    dist?: { tarball?: unknown; integrity?: unknown; shasum?: unknown };
  };
  try {
    meta = (await res.json()) as typeof meta;
  } catch {
    return {
      ok: false,
      transient: true,
      message: `解析 ${cli.packageName}@${versionOrTag} 元数据 JSON 失败`,
    };
  }
  const version = typeof meta.version === 'string' ? meta.version.trim() : '';
  const tarballUrl =
    typeof meta.dist?.tarball === 'string'
      ? meta.dist.tarball.trim()
      : buildNpmTarballUrl(cli.packageName, version, base);
  if (version === '' || !/^https?:\/\//i.test(tarballUrl)) {
    return {
      ok: false,
      transient: false,
      message: `npm 元数据缺少合法 version 或 tarball (${url})`,
    };
  }
  if (/^https:\/\//i.test(base) && !/^https:\/\//i.test(tarballUrl)) {
    return {
      ok: false,
      transient: false,
      message: `拒绝从 HTTPS 注册表降级至非 HTTPS 的 tarball 地址 (${tarballUrl})`,
    };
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
  cli: DiscoveredHomebrewCli,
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
    testHelpMatch: cli.testHelpMatch,
  };
}

const defaultSleep = (ms: number): Promise<void> =>
  new Promise((resolveTimer) => {
    setTimeout(resolveTimer, ms);
  });

/** 为 `.tgz` 重试请求附加缓存穿透查询参数, 绕过边缘 CDN 的 404 负缓存 */
export function appendCacheBuster(rawUrl: string, tag: string): string {
  const url = new URL(rawUrl);
  url.searchParams.set('_cb', tag);
  return url.toString();
}

async function fetchTarballOnce(
  requestUrl: string,
  fetchFn: FetchLike,
  timeoutMs: number,
): Promise<
  | { ok: true; response: Response }
  | { ok: false; transient: boolean; status?: number; message: string }
> {
  try {
    const response = await fetchFn(requestUrl, {
      headers: { 'Cache-Control': 'no-cache', Pragma: 'no-cache' },
      signal: AbortSignal.timeout(timeoutMs),
    });
    return { ok: true, response };
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    return { ok: false, transient: true, message: `异常: ${msg}` };
  }
}

async function downloadVerifiedTarball(
  cli: DiscoveredHomebrewCli,
  meta: Extract<VersionMetaResult, { ok: true }>,
  fetchFn: FetchLike,
  timeoutMs: number,
  cacheBustTag?: string,
): Promise<
  | { ok: true; spec: HomebrewFormulaSpec }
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
    spec: buildFormulaSpec(
      cli,
      meta.version,
      meta.tarballUrl,
      computeSha256Hex(bytes),
    ),
  };
}

type MetaProbeResult =
  | { ok: true; meta: Extract<VersionMetaResult, { ok: true }> }
  | { ok: false; hardError?: string; waitReason: string };

async function probePublishedMeta(
  cli: DiscoveredHomebrewCli,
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

/**
 * 拉取已发布版本并确保满足版本可见性屏障与 tarball 可下载校验。
 */
export async function resolvePublishedFormulaSpec(
  cli: DiscoveredHomebrewCli,
  options: ResolvePublishedOptions,
): Promise<HomebrewFormulaSpec> {
  const base = options.registry.replace(/\/+$/, '');
  const requireWorkspace = options.requireWorkspaceVersion !== false;
  const waitTimeoutMs = Math.max(
    0,
    options.waitTimeoutMs ?? DEFAULT_WAIT_TIMEOUT_MS,
  );
  const retryIntervalMs = Math.max(
    1,
    options.retryIntervalMs ?? DEFAULT_RETRY_INTERVAL_MS,
  );
  const tarballSettleMs = Math.max(
    0,
    options.tarballSettleMs ?? DEFAULT_TARBALL_SETTLE_MS,
  );
  const fetchTimeoutMs = options.fetchTimeoutMs ?? DEFAULT_FETCH_TIMEOUT_MS;
  const fetchFn = options.fetchFn ?? (fetch as FetchLike);
  const sleepFn = options.sleepFn ?? defaultSleep;
  const nowFn = options.nowFn ?? Date.now;
  const logFn =
    options.logFn ?? ((line: string) => process.stderr.write(`${line}\n`));

  const minVersion = cli.workspaceVersion.trim();
  const hasMinVersion =
    requireWorkspace && parseSemverBasic(minVersion) !== null;
  const deadline = nowFn() + waitTimeoutMs;
  let attempt = 0;
  let lockedMeta: Extract<VersionMetaResult, { ok: true }> | null = null;
  let waitedForMeta = false;
  let settledAfterMeta = false;
  let tarballAttempt = 0;

  while (true) {
    attempt += 1;
    let waitReason = '';

    if (lockedMeta === null) {
      const probe = await probePublishedMeta(
        cli,
        base,
        minVersion,
        hasMinVersion,
        fetchFn,
        fetchTimeoutMs,
      );
      if (probe.ok) {
        lockedMeta = probe.meta;
        const remainingForSettle = deadline - nowFn();
        if (
          waitedForMeta &&
          !settledAfterMeta &&
          tarballSettleMs > 0 &&
          remainingForSettle > 0
        ) {
          settledAfterMeta = true;
          const settleMs = Math.min(tarballSettleMs, remainingForSettle);
          logFn(
            `⏳ ${cli.packageName}@${lockedMeta.version} 元数据刚可见, 等待 ${Math.max(1, Math.ceil(settleMs / 1000))}s 待 npm tarball 复制就绪...`,
          );
          await sleepFn(settleMs);
        }
      } else {
        if (probe.hardError !== undefined) throw new Error(probe.hardError);
        waitedForMeta = true;
        waitReason = probe.waitReason;
      }
    }

    if (lockedMeta !== null) {
      tarballAttempt += 1;
      const cacheBustTag =
        tarballAttempt > 1 ? `${nowFn()}-${tarballAttempt}` : undefined;
      const dl = await downloadVerifiedTarball(
        cli,
        lockedMeta,
        fetchFn,
        fetchTimeoutMs,
        cacheBustTag,
      );
      if (dl.ok) return dl.spec;
      if (!dl.transient) throw new Error(dl.message);
      waitReason = dl.message;
    }

    const remaining = deadline - nowFn();
    if (remaining <= 0) {
      throw new Error(
        `等待 npm 发布可见超时 (${Math.round(waitTimeoutMs / 1000)}s, 共 ${attempt} 次): ${waitReason}`,
      );
    }
    const pauseMs = Math.min(retryIntervalMs, remaining);
    logFn(
      `⏳ ${waitReason} — 第 ${attempt} 次探测未就绪, ${Math.max(1, Math.ceil(pauseMs / 1000))}s 后重试...`,
    );
    await sleepFn(pauseMs);
  }
}

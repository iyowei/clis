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
import {
  DEFAULT_RELEASE_REPO,
  type DiscoveredHomebrewCli,
  type HomebrewFormulaSpec,
  buildGithubReleaseAssetUrl,
  buildGithubReleaseTag,
  buildHomebrewBundleAssetName,
} from './homebrew-formula-core.ts';
import {
  DEFAULT_RELEASE_RETRY_INTERVAL_MS,
  DEFAULT_RELEASE_WAIT_TIMEOUT_MS,
  defaultSleep,
  downloadAndVerifyReleaseAsset,
  fetchGithubReleaseByTag,
  uploadGithubReleaseAsset,
} from './homebrew-github-api.ts';
import { type FetchLike, assertSafeGithubRepo } from './homebrew-http.ts';
import {
  HOMEBREW_NATIVE_TARGETS,
  type NativeTarget,
} from './homebrew-native-bundle.ts';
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
import {
  platformAssetSuffix,
  toHomebrewPlatform,
} from './homebrew-platform-assets.ts';
import { buildPlatformFormulaSpec } from './homebrew-platform-spec.ts';

export {
  type GithubReleaseAsset,
  type GithubReleaseRecord,
  downloadAndVerifyReleaseAsset,
  fetchGithubReleaseByTag,
  uploadGithubReleaseAsset,
} from './homebrew-github-api.ts';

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

/** 编排 `offline-bundle` CLI 的发布校验、幂等资产复用、离线装配与可选上传 */
export async function resolveOfflineBundleFormulaSpec(
  cli: DiscoveredHomebrewCli,
  options: ResolveOfflineBundleOptions,
): Promise<HomebrewFormulaSpec> {
  const releaseRepo = assertSafeGithubRepo(
    options.releaseRepo ?? DEFAULT_RELEASE_REPO,
    '--release-repo',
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

  const defaultReleaseWait = uploadToRelease
    ? Math.min(
        DEFAULT_RELEASE_WAIT_TIMEOUT_MS,
        options.waitTimeoutMs ?? DEFAULT_RELEASE_WAIT_TIMEOUT_MS,
      )
    : 0;
  const release = await fetchGithubReleaseByTag({
    repo: releaseRepo,
    tag,
    token: options.githubToken,
    requireExists: uploadToRelease,
    waitTimeoutMs: options.releaseWaitTimeoutMs ?? defaultReleaseWait,
    retryIntervalMs:
      options.releaseRetryIntervalMs ?? DEFAULT_RELEASE_RETRY_INTERVAL_MS,
    fetchTimeoutMs,
    fetchFn,
    sleepFn,
    nowFn,
    logFn,
  });

  const nativeScopes = cli.nativeScopes ?? [];
  const targets: ReadonlyArray<NativeTarget | undefined> =
    nativeScopes.length > 0 ? HOMEBREW_NATIVE_TARGETS : [undefined];
  let npmTgzBytes: Uint8Array | undefined;
  const resolved: Array<{
    target: NativeTarget | undefined;
    url: string;
    sha256: string;
  }> = [];

  for (const target of targets) {
    const suffix =
      target === undefined ? undefined : platformAssetSuffix(target);
    const assetName = buildHomebrewBundleAssetName(
      cli.formula,
      meta.version,
      suffix,
    );
    const existing = release?.assets.find(
      (a) => a.name === assetName && a.state === 'uploaded' && a.size > 0,
    );
    if (existing !== undefined) {
      const verified = await downloadAndVerifyReleaseAsset({
        asset: existing,
        fetchTimeoutMs,
        fetchFn,
        sleepFn,
      });
      logFn(
        `✓ 复用已有 GitHub Release 离线捆绑包 ${assetName} (${(verified.size / (1024 * 1024)).toFixed(2)} MiB)`,
      );
      resolved.push({ target, url: verified.url, sha256: verified.sha256 });
      continue;
    }

    npmTgzBytes ??= (await downloadPublishedNpmTarball(cli, meta, options))
      .bytes;
    const bundle = await assembleOfflineHomebrewBundle({
      cli,
      version: meta.version,
      npmTgzBytes,
      registry: options.registry,
      installDepsFn: options.installDepsFn,
      ...(target !== undefined ? { target } : {}),
    });
    const mib = (bundle.tarGzBytes.byteLength / (1024 * 1024)).toFixed(2);
    const nativeNote =
      target === undefined ? '0 原生二进制' : `仅含 ${suffix} 预编译包`;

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
        `✓ 已上传离线捆绑包 ${assetName} (${mib} MiB, ${bundle.audit.fileCount} 文件, ${nativeNote})`,
      );
      resolved.push({ target, url: uploaded.url, sha256: uploaded.sha256 });
      continue;
    }

    const previewUrl = buildGithubReleaseAssetUrl(
      releaseRepo,
      cli.packageName,
      meta.version,
      cli.formula,
      suffix,
    );
    logFn(
      `[dry-run] 已本地装配离线捆绑包 ${assetName} (${mib} MiB, ${bundle.audit.fileCount} 文件, sha256=${bundle.sha256}, 未上传远端)`,
    );
    resolved.push({ target, url: previewUrl, sha256: bundle.sha256 });
  }

  const [only] = resolved;
  if (only !== undefined && only.target === undefined) {
    return buildFormulaSpec(cli, meta.version, only.url, only.sha256);
  }
  return buildPlatformFormulaSpec(
    cli,
    meta.version,
    resolved.flatMap((r) =>
      r.target === undefined
        ? []
        : [{ ...toHomebrewPlatform(r.target), url: r.url, sha256: r.sha256 }],
    ),
  );
}

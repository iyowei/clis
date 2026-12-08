/**
 * Homebrew 离线捆绑包的 GitHub Release tag / 资产名 / 下载 URL 构造 (纯函数, 严格白名单校验)。
 */

const SAFE_REPO_RE = /^[a-z0-9][a-z0-9._-]*\/[a-z0-9][a-z0-9._-]*$/i;
const SAFE_FORMULA_SLUG_RE = /^[a-z0-9][a-z0-9-]*$/i;
const SAFE_VERSION_RE = /^[0-9A-Za-z._+-]+$/;
const SAFE_PKG_NAME_RE = /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;

/** 构造 multi-semantic-release 对应的 GitHub Release tag (形如 `@iyowei/rim-cli@1.0.0`) */
export function buildGithubReleaseTag(
  packageName: string,
  version: string,
): string {
  const pkg = packageName.trim();
  const ver = version.trim();
  if (!SAFE_PKG_NAME_RE.test(pkg) || pkg.includes('..')) {
    throw new Error(`非法 npm 包名: "${packageName}"`);
  }
  if (!SAFE_VERSION_RE.test(ver) || ver.includes('..')) {
    throw new Error(`非法版本号: "${version}"`);
  }
  return `${pkg}@${ver}`;
}

/** 构造纯 JS 离线 Homebrew 捆绑包文件名 (形如 `rim-homebrew-1.0.0.tar.gz`) */
export function buildHomebrewBundleAssetName(
  formula: string,
  version: string,
  platformSuffix?: string,
): string {
  const slug = formula.trim();
  const ver = version.trim();
  if (!SAFE_FORMULA_SLUG_RE.test(slug)) {
    throw new Error(`非法 Homebrew Formula 名称: "${formula}"`);
  }
  if (!SAFE_VERSION_RE.test(ver) || ver.includes('..')) {
    throw new Error(`非法版本号: "${version}"`);
  }
  if (platformSuffix === undefined) return `${slug}-homebrew-${ver}.tar.gz`;
  if (!/^[a-z0-9]+-[a-z0-9]+$/.test(platformSuffix)) {
    throw new Error(`非法平台后缀: "${platformSuffix}"`);
  }
  return `${slug}-homebrew-${ver}-${platformSuffix}.tar.gz`;
}

/** 构造离线捆绑包在 GitHub Releases 上的标准下载 URL (对含 `/` 的 scoped tag 进行百分号编码) */
export function buildGithubReleaseAssetUrl(
  repo: string,
  packageName: string,
  version: string,
  formula: string,
  platformSuffix?: string,
): string {
  const cleanedRepo = repo.trim();
  if (
    !SAFE_REPO_RE.test(cleanedRepo) ||
    cleanedRepo.split('/').some((seg) => seg === '.' || seg === '..')
  ) {
    throw new Error(`非法 GitHub 仓库标识: "${repo}"`);
  }
  const tag = buildGithubReleaseTag(packageName, version);
  const asset = buildHomebrewBundleAssetName(formula, version, platformSuffix);
  return `https://github.com/${cleanedRepo}/releases/download/${encodeURIComponent(tag)}/${asset}`;
}

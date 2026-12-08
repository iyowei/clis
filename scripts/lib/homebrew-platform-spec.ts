/**
 * 带原生预编译依赖的 CLI 的公式规格构造 (按平台分发的捆绑包资产)。
 */
import type {
  DiscoveredHomebrewCli,
  HomebrewFormulaSpec,
} from './homebrew-formula-core.ts';
import { HOMEBREW_NATIVE_TARGETS } from './homebrew-native-bundle.ts';
import {
  type PublishedFormulaCli,
  buildFormulaSpec,
} from './homebrew-npm-fetch.ts';
import {
  type HomebrewPlatformAsset,
  platformAssetSuffix,
  toHomebrewPlatform,
} from './homebrew-platform-assets.ts';
import { buildGithubReleaseAssetUrl } from './homebrew-release-names.ts';

/** 带原生预编译依赖的 CLI: 以各平台捆绑包资产构造公式规格 (顶层 url / sha256 取首个资产仅作占位校验) */
export function buildPlatformFormulaSpec(
  cli: PublishedFormulaCli,
  version: string,
  platformAssets: readonly HomebrewPlatformAsset[],
): HomebrewFormulaSpec {
  const first = platformAssets[0];
  if (first === undefined) throw new Error('平台资产列表不能为空');
  return {
    ...buildFormulaSpec(cli, version, first.url, first.sha256),
    platformAssets: [...platformAssets],
  };
}

/** `--from-local` 离线预览: 各平台资产指向 GitHub Release 标准地址, sha256 用占位值 */
export function buildPreviewPlatformFormulaSpec(
  cli: DiscoveredHomebrewCli,
  releaseRepo: string,
  placeholderSha256: string,
): HomebrewFormulaSpec {
  return buildPlatformFormulaSpec(
    cli,
    cli.workspaceVersion,
    HOMEBREW_NATIVE_TARGETS.map((target) => ({
      ...toHomebrewPlatform(target),
      url: buildGithubReleaseAssetUrl(
        releaseRepo,
        cli.packageName,
        cli.workspaceVersion,
        cli.formula,
        platformAssetSuffix(target),
      ),
      sha256: placeholderSha256,
    })),
  );
}

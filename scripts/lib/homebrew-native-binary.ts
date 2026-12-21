/**
 * 原生二进制 Rust CLI (`runtime: "native-binary"`) 的 Homebrew 发现与离线预览规格构造。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import type {
  DiscoveredHomebrewCli,
  HomebrewFormulaSpec,
} from './homebrew-formula-core.ts';
import { type ToolsManifest, isNativeBinaryTool } from './tools-manifest.ts';

/** 校验一组 Ruby Formula 源码文件的语法 (`ruby -c`) */
export function verifyRubySyntax(files: readonly string[]): void {
  for (const file of files) {
    const res = spawnSync('ruby', ['-c', file], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 20_000,
    });
    if (res.error !== undefined) {
      throw new Error(`ruby 语法校验启动失败 (${file}): ${res.error.message}`);
    }
    if (res.status !== 0) {
      throw new Error(
        `ruby 语法校验未通过 (${file}): ${(res.stderr || res.stdout).trim()}`,
      );
    }
  }
}

/** 筛选目标 Homebrew Formula CLI 列表 (离线 `--from-local` 允许显式预览未首发原生二进制) */
export function selectTargetHomebrewClis(
  all: readonly DiscoveredHomebrewCli[],
  tool?: string,
  allowLocalPreviewNative = false,
): DiscoveredHomebrewCli[] {
  if (tool === undefined) return all.filter((c) => c.eligible);
  const hit = all.find((c) => c.formula === tool || c.packageName === tool);
  if (hit === undefined) throw new Error(`工作区中未找到 CLI 工具: "${tool}"`);
  if (
    !hit.eligible &&
    !(allowLocalPreviewNative && hit.runtime === 'native-binary')
  ) {
    throw new Error(
      `工具 "${hit.formula}" (${hit.packageName}) 暂不符合 Homebrew 离线 Formula 条件: ${hit.skipReason ?? '未知'}`,
    );
  }
  return [hit];
}

const REPO_GITHUB_BASE = 'https://github.com/iyowei/clis';

export interface NativeCatalogProfile {
  desc?: string;
  macosOnly?: boolean;
  caveats?: string;
  testHelpMatch?: string;
}

/** 从 `tools.manifest.json` 发现 `runtime: "native-binary"` 原生 Rust CLI 条目 */
export function discoverNativeBinaryHomebrewClis(
  repoRoot: string,
  manifest: ToolsManifest | null,
  catalog: Readonly<Record<string, NativeCatalogProfile>>,
  sanitizeDesc: (raw: string, formulaName: string) => string,
): DiscoveredHomebrewCli[] {
  const out: DiscoveredHomebrewCli[] = [];
  for (const tool of manifest?.tools ?? []) {
    if (!isNativeBinaryTool(tool)) continue;
    const cargoPath = join(repoRoot, tool.cliDir, 'Cargo.toml');
    if (!existsSync(cargoPath)) continue;
    const cargoText = readFileSync(cargoPath, 'utf8');
    const version =
      cargoText.match(/^version\s*=\s*"([^"]+)"/m)?.[1] ?? '0.0.0';
    const isPrivate = /^\s*publish\s*=\s*false\b/m.test(cargoText);
    const profile = catalog[tool.bin];
    const desc = profile?.desc ?? sanitizeDesc(tool.descEn, tool.bin);
    const homepage = `${REPO_GITHUB_BASE}/tree/main/${tool.cliDir}`;
    const skipReason = isPrivate
      ? '包标记为 publish = false (尚未在 GitHub Releases 公开发布原生二进制)'
      : undefined;

    out.push({
      formula: tool.bin,
      packageName: tool.package,
      dir: tool.cliDir,
      workspaceVersion: version,
      binRel: tool.bin,
      distFile: tool.bin,
      license: 'MIT',
      desc,
      homepage,
      macosOnly: profile?.macosOnly === true,
      ...(profile?.caveats !== undefined ? { caveats: profile.caveats } : {}),
      testHelpMatch: profile?.testHelpMatch ?? 'Usage',
      runtime: 'native-binary',
      runtimeDeps: [],
      bundleMode: 'offline-bundle',
      nativeScopes: [],
      eligible: skipReason === undefined,
      ...(skipReason !== undefined ? { skipReason } : {}),
    });
  }
  return out;
}

/** 为原生二进制 CLI 构造四平台 (`on_macos`/`on_linux` × `on_arm`/`on_intel`) 本地预览 Formula 规格 */
export function buildPreviewNativeFormulaSpec(
  cli: DiscoveredHomebrewCli,
  releaseRepo: string,
  placeholderSha256: string,
): HomebrewFormulaSpec {
  const tag = `${cli.formula}@v${cli.workspaceVersion}`;
  const assets = [
    {
      os: 'macos' as const,
      arch: 'arm' as const,
      url: `https://github.com/${releaseRepo}/releases/download/${tag}/${cli.formula}-${cli.workspaceVersion}-aarch64-apple-darwin.tar.gz`,
      sha256: placeholderSha256,
    },
    {
      os: 'macos' as const,
      arch: 'intel' as const,
      url: `https://github.com/${releaseRepo}/releases/download/${tag}/${cli.formula}-${cli.workspaceVersion}-x86_64-apple-darwin.tar.gz`,
      sha256: placeholderSha256,
    },
    {
      os: 'linux' as const,
      arch: 'arm' as const,
      url: `https://github.com/${releaseRepo}/releases/download/${tag}/${cli.formula}-${cli.workspaceVersion}-aarch64-unknown-linux-gnu.tar.gz`,
      sha256: placeholderSha256,
    },
    {
      os: 'linux' as const,
      arch: 'intel' as const,
      url: `https://github.com/${releaseRepo}/releases/download/${tag}/${cli.formula}-${cli.workspaceVersion}-x86_64-unknown-linux-gnu.tar.gz`,
      sha256: placeholderSha256,
    },
  ];
  return {
    formula: cli.formula,
    packageName: cli.packageName,
    version: cli.workspaceVersion,
    desc: cli.desc,
    homepage: cli.homepage,
    tarballUrl: assets[0]!.url,
    sha256: placeholderSha256,
    license: cli.license,
    binRel: cli.binRel,
    macosOnly: cli.macosOnly,
    ...(cli.caveats !== undefined ? { caveats: cli.caveats } : {}),
    testHelpMatch: cli.testHelpMatch,
    runtime: 'native-binary',
    platformAssets: assets,
  };
}

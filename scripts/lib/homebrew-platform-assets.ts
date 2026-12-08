/**
 * 按平台分发的离线捆绑包 (带原生预编译依赖的 CLI, 如 `watermark` 的 sharp `@img/*`) 的 Formula 源码段与命名。
 *
 * 每个 Homebrew 目标平台 (macOS / Linux × arm64 / x64) 各有一份只含本平台预编译包的捆绑包,
 * 公式用 `on_macos` / `on_linux` + `on_arm` / `on_intel` 选择对应下载地址: 用户只下载自己平台那一份
 * (约单平台体积), 且无需装配期之外的任何联网。
 */

export interface HomebrewPlatformAsset {
  os: 'macos' | 'linux';
  arch: 'arm' | 'intel';
  url: string;
  sha256: string;
}

/** npm `os` / `cpu` 字段值到 Homebrew `on_*` 块的映射 */
export function toHomebrewPlatform(target: {
  os: 'darwin' | 'linux';
  cpu: 'arm64' | 'x64';
}): Pick<HomebrewPlatformAsset, 'os' | 'arch'> {
  return {
    os: target.os === 'darwin' ? 'macos' : 'linux',
    arch: target.cpu === 'arm64' ? 'arm' : 'intel',
  };
}

/** 资产文件名里的平台后缀 (形如 `darwin-arm64`) */
export function platformAssetSuffix(target: {
  os: 'darwin' | 'linux';
  cpu: 'arm64' | 'x64';
}): string {
  return `${target.os}-${target.cpu}`;
}

const SAFE_SHA_RE = /^[a-f0-9]{64}$/i;
const SAFE_URL_RE = /^https?:\/\/[^\s"\\#]+$/i;

function block(asset: HomebrewPlatformAsset, indent: string): string[] {
  if (!SAFE_SHA_RE.test(asset.sha256)) {
    throw new Error(`平台资产 sha256 必须为 64 位十六进制: "${asset.sha256}"`);
  }
  if (!SAFE_URL_RE.test(asset.url)) {
    throw new Error(`平台资产 url 必须为安全的 http(s) 地址: "${asset.url}"`);
  }
  return [
    `${indent}url "${asset.url}"`,
    `${indent}sha256 "${asset.sha256.toLowerCase()}"`,
  ];
}

/** 渲染 `on_macos` / `on_linux` 平台下载块 (缺失任一平台组合时该组合不渲染) */
export function renderPlatformSourceLines(
  assets: readonly HomebrewPlatformAsset[],
  version: string,
): string[] {
  if (!/^[0-9A-Za-z._+-]+$/.test(version)) {
    throw new Error(`非法版本号: "${version}"`);
  }
  // 各平台资产文件名带平台后缀, Homebrew 无法从 url 推断版本 (会误判成 `64` 之类), 必须显式声明
  const lines: string[] = [`  version "${version}"`];
  for (const os of ['macos', 'linux'] as const) {
    const ofOs = assets.filter((a) => a.os === os);
    if (ofOs.length === 0) continue;
    lines.push(`  on_${os} do`);
    for (const arch of ['arm', 'intel'] as const) {
      const hit = ofOs.find((a) => a.arch === arch);
      if (hit === undefined) continue;
      lines.push(`    on_${arch} do`, ...block(hit, '      '), '    end');
    }
    lines.push('  end');
  }
  if (lines.length === 1) throw new Error('平台资产列表不能为空');
  return lines;
}

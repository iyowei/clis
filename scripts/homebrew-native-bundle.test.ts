/**
 * Homebrew 原生预编译依赖离线捆绑 (`homebrew.nativeScopes`, 如 sharp 的 `@img`) 单测 (纯离线, 零外网):
 * 按平台装配、审计例外边界、按平台分发的公式渲染、Release 资产编排与清单校验。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

import {
  type DiscoveredHomebrewCli,
  buildGithubReleaseAssetUrl,
  buildHomebrewBundleAssetName,
  computeSha256Hex,
  discoverHomebrewClis,
  renderHomebrewFormula,
} from './lib/homebrew-formula-core.ts';
import { resolveOfflineBundleFormulaSpec } from './lib/homebrew-github-release.ts';
import {
  HOMEBREW_NATIVE_TARGETS,
  type NativeTarget,
  assertTargetHasNative,
  stripBindingGyp,
} from './lib/homebrew-native-bundle.ts';
import { assembleOfflineHomebrewBundle } from './lib/homebrew-offline-bundle.ts';
import {
  platformAssetSuffix,
  renderPlatformSourceLines,
  toHomebrewPlatform,
} from './lib/homebrew-platform-assets.ts';
import { buildPreviewPlatformFormulaSpec } from './lib/homebrew-platform-spec.ts';
import {
  extractSafeTarGz,
  packDirectoryToDeterministicTarGz,
} from './lib/homebrew-tar.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import { parseToolsManifest } from './lib/tools-manifest.ts';
import { REPO_ROOT } from './lint-doc-shared.ts';

const tmpDirs: string[] = [];

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

function newTmp(prefix: string): string {
  const dir = makeTmpRoot(prefix);
  tmpDirs.push(dir);
  return dir;
}

const MACHO = Buffer.concat([
  Buffer.from('cffaedfe', 'hex'),
  Buffer.alloc(60, 1),
]);

const WATERMARK_CLI: DiscoveredHomebrewCli = {
  formula: 'watermark',
  packageName: '@iyowei/watermark-cli',
  dir: 'packages/watermark-cli',
  workspaceVersion: '1.0.0',
  binRel: 'bin/watermark.mjs',
  license: 'MIT',
  desc: 'High-performance image watermarking CLI powered by libvips',
  homepage: 'https://github.com/iyowei/clis/tree/main/packages/watermark-cli',
  macosOnly: false,
  testHelpMatch: 'Usage',
  runtimeDeps: ['sharp'],
  bundleMode: 'offline-bundle',
  nativeScopes: ['@img'],
  eligible: true,
};

function writePkg(dir: string, json: Record<string, unknown>): void {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'package.json'), JSON.stringify(json));
}

/** 模拟 `bun install --os --cpu`: 写入 sharp 本体 + 仅该目标平台的预编译包 (含 Mach-O 魔数文件与 binding.gyp) */
function fakeInstall(
  dir: string,
  _registry: string,
  target?: NativeTarget,
): void {
  const nm = join(dir, 'node_modules');
  writePkg(join(nm, 'sharp'), {
    name: 'sharp',
    version: '0.35.6',
    scripts: { test: 'x' },
  });
  writeFileSync(join(nm, 'sharp', 'index.js'), 'module.exports = {};\n');
  mkdirSync(join(nm, 'sharp', 'src'), { recursive: true });
  writeFileSync(join(nm, 'sharp', 'src', 'binding.gyp'), '{}');
  writePkg(join(nm, '@img', 'colour'), {
    name: '@img/colour',
    version: '1.1.0',
  });
  if (target === undefined) return;
  const plat = platformAssetSuffix(target);
  for (const name of [`sharp-${plat}`, `sharp-libvips-${plat}`]) {
    writePkg(join(nm, '@img', name), {
      name: `@img/${name}`,
      version: '1.0.0',
      os: [target.os],
      cpu: [target.cpu],
    });
    mkdirSync(join(nm, '@img', name, 'lib'), { recursive: true });
    writeFileSync(join(nm, '@img', name, 'lib', `${plat}.node`), MACHO);
  }
}

function cleanPackage(root: string): Uint8Array {
  const dir = join(root, 'package');
  mkdirSync(join(dir, 'bin'), { recursive: true });
  mkdirSync(join(dir, 'dist'), { recursive: true });
  const cliJs = Buffer.from('console.log("wm");\n');
  writeFileSync(
    join(dir, 'package.json'),
    JSON.stringify({
      name: '@iyowei/watermark-cli',
      version: '1.0.0',
      bin: { watermark: 'bin/watermark.mjs' },
      dependencies: { sharp: '0.35.6' },
    }),
  );
  writeFileSync(join(dir, 'bin', 'watermark.mjs'), '#!/usr/bin/env node\n');
  writeFileSync(join(dir, 'bin', 'bunfig.toml'), 'env = false\npreload = []\n');
  writeFileSync(join(dir, 'dist', 'cli.js'), cliJs);
  writeFileSync(
    join(dir, 'dist', 'manifest.json'),
    JSON.stringify({ schemaVersion: 1, cliSha256: computeSha256Hex(cliJs) }),
  );
  return packDirectoryToDeterministicTarGz(dir, 'package');
}

describe('目标平台清单与装配期辅助', () => {
  test('4 个 Homebrew 目标: macOS / Linux × arm64 / x64, Linux 仅 glibc', () => {
    expect(HOMEBREW_NATIVE_TARGETS.map((t) => platformAssetSuffix(t))).toEqual([
      'darwin-arm64',
      'darwin-x64',
      'linux-x64',
      'linux-arm64',
    ]);
    expect(
      HOMEBREW_NATIVE_TARGETS.filter((t) => t.os === 'linux').every(
        (t) => t.libc === 'glibc',
      ),
    ).toBe(true);
    expect(toHomebrewPlatform({ os: 'darwin', cpu: 'arm64' })).toEqual({
      os: 'macos',
      arch: 'arm',
    });
    expect(toHomebrewPlatform({ os: 'linux', cpu: 'x64' })).toEqual({
      os: 'linux',
      arch: 'intel',
    });
  });

  test('stripBindingGyp 只删 binding.gyp 并返回数量', () => {
    const dir = newTmp('hb-gyp-');
    mkdirSync(join(dir, 'a', 'b'), { recursive: true });
    writeFileSync(join(dir, 'a', 'binding.gyp'), '{}');
    writeFileSync(join(dir, 'a', 'b', 'Binding.GYP'), '{}');
    writeFileSync(join(dir, 'a', 'keep.js'), '');
    expect(stripBindingGyp(dir)).toBe(2);
    expect(readdirSync(join(dir, 'a')).sort()).toEqual(['b', 'keep.js']);
  });

  test('assertTargetHasNative: 只认 os / cpu 精确匹配的包', () => {
    const dir = newTmp('hb-has-native-');
    fakeInstall(dir, '', HOMEBREW_NATIVE_TARGETS[0]);
    const nm = join(dir, 'node_modules');
    expect(() =>
      assertTargetHasNative(nm, ['@img'], HOMEBREW_NATIVE_TARGETS[0]!),
    ).not.toThrow();
    expect(() =>
      assertTargetHasNative(nm, ['@img'], HOMEBREW_NATIVE_TARGETS[1]!),
    ).toThrow(/缺少目标平台 darwin-x64/);
    expect(() =>
      assertTargetHasNative(nm, ['@nope'], HOMEBREW_NATIVE_TARGETS[0]!),
    ).toThrow(/缺少目标平台/);
  });
});

describe('assembleOfflineHomebrewBundle 按平台装配与审计例外', () => {
  const assemble = (
    tgz: Uint8Array,
    options: {
      cli?: DiscoveredHomebrewCli;
      target?: NativeTarget;
      install?: (dir: string, reg: string, t?: NativeTarget) => void;
    } = {},
  ) =>
    assembleOfflineHomebrewBundle({
      cli: options.cli ?? WATERMARK_CLI,
      version: '1.0.0',
      npmTgzBytes: tgz,
      registry: 'https://registry.npmjs.org',
      installDepsFn: options.install ?? fakeInstall,
      ...(options.target !== undefined ? { target: options.target } : {}),
    });

  test('每个目标只含本平台预编译包, 不同平台产物各异且同平台打包确定', async () => {
    const tgz = cleanPackage(newTmp('hb-native-src-'));
    const shas = new Set<string>();
    for (const target of HOMEBREW_NATIVE_TARGETS) {
      const b1 = await assemble(tgz, { target });
      const b2 = await assemble(tgz, { target });
      expect(b1.sha256).toBe(b2.sha256);
      shas.add(b1.sha256);
      const out = newTmp('hb-native-out-');
      extractSafeTarGz(b1.tarGzBytes, out);
      const img = readdirSync(join(out, 'package', 'node_modules', '@img'))
        .filter((n) => n !== 'colour')
        .sort();
      const plat = platformAssetSuffix(target);
      expect(img).toEqual([`sharp-${plat}`, `sharp-libvips-${plat}`].sort());
      expect(
        existsSync(
          join(out, 'package', 'node_modules', 'sharp', 'src', 'binding.gyp'),
        ),
      ).toBe(false);
    }
    expect(shas.size).toBe(4);
  });

  test('带原生依赖的包必须指定目标平台', async () => {
    const tgz = cleanPackage(newTmp('hb-native-src0-'));
    await expect(assemble(tgz)).rejects.toThrow(/目标平台 target/);
  });

  test('--os / --cpu 被忽略 (装成别的平台) 时显式失败', async () => {
    const tgz = cleanPackage(newTmp('hb-native-src1-'));
    await expect(
      assemble(tgz, {
        target: HOMEBREW_NATIVE_TARGETS[1]!,
        install: (dir, reg) =>
          fakeInstall(dir, reg, HOMEBREW_NATIVE_TARGETS[0]),
      }),
    ).rejects.toThrow(/缺少目标平台 darwin-x64/);
  });

  test('未声明 nativeScopes 的包仍拒绝任何原生二进制', async () => {
    const tgz = cleanPackage(newTmp('hb-native-src2-'));
    await expect(
      assemble(tgz, {
        cli: { ...WATERMARK_CLI, nativeScopes: [] },
        install: (dir, reg) =>
          fakeInstall(dir, reg, HOMEBREW_NATIVE_TARGETS[0]),
      }),
    ).rejects.toThrow(/原生二进制/);
  });

  test('scope 之外的原生二进制仍被拒 (例外不外溢)', async () => {
    const tgz = cleanPackage(newTmp('hb-native-src3-'));
    await expect(
      assemble(tgz, {
        target: HOMEBREW_NATIVE_TARGETS[0]!,
        install: (dir, reg, t) => {
          fakeInstall(dir, reg, t);
          writeFileSync(join(dir, 'node_modules', 'sharp', 'evil.bin'), MACHO);
        },
      }),
    ).rejects.toThrow(/node_modules\/sharp\/evil\.bin/);
  });
});

describe('按平台分发的公式与资产命名', () => {
  test('资产名 / URL 带平台后缀并拒绝非法后缀', () => {
    expect(buildHomebrewBundleAssetName('watermark', '1.0.0')).toBe(
      'watermark-homebrew-1.0.0.tar.gz',
    );
    expect(
      buildHomebrewBundleAssetName('watermark', '1.0.0', 'darwin-arm64'),
    ).toBe('watermark-homebrew-1.0.0-darwin-arm64.tar.gz');
    expect(
      buildGithubReleaseAssetUrl(
        'iyowei/clis',
        '@iyowei/watermark-cli',
        '1.0.0',
        'watermark',
        'linux-x64',
      ),
    ).toBe(
      'https://github.com/iyowei/clis/releases/download/%40iyowei%2Fwatermark-cli%401.0.0/watermark-homebrew-1.0.0-linux-x64.tar.gz',
    );
    expect(() =>
      buildHomebrewBundleAssetName('watermark', '1.0.0', '../x'),
    ).toThrow(/平台后缀/);
  });

  test('渲染 on_macos / on_linux × on_arm / on_intel 下载块, 顶层不再有 url / sha256, ruby -c 通过', () => {
    const spec = buildPreviewPlatformFormulaSpec(
      WATERMARK_CLI,
      'iyowei/clis',
      'a'.repeat(64),
    );
    const rb = renderHomebrewFormula(spec);
    for (const frag of [
      '  version "1.0.0"',
      '  on_macos do',
      '    on_arm do',
      '    on_intel do',
      '  on_linux do',
      'watermark-homebrew-1.0.0-darwin-arm64.tar.gz',
      'watermark-homebrew-1.0.0-darwin-x64.tar.gz',
      'watermark-homebrew-1.0.0-linux-x64.tar.gz',
      'watermark-homebrew-1.0.0-linux-arm64.tar.gz',
    ]) {
      expect(rb).toContain(frag);
    }
    expect(rb).not.toMatch(/^ {2}url /m);
    expect(rb).not.toMatch(/^ {2}sha256 /m);
    expect(rb).not.toContain('host_os');
    expect(rb).not.toContain('"install", "--production"');

    const probe = spawnSync('ruby', ['--version'], {
      stdio: 'ignore',
      timeout: 20_000,
    });
    if (probe.status === 0) {
      const file = join(newTmp('hb-native-rb-'), 'watermark.rb');
      writeFileSync(file, rb);
      const check = spawnSync('ruby', ['-c', file], {
        encoding: 'utf8',
        timeout: 20_000,
      });
      expect(check.status, check.stderr).toBe(0);
    }
  }, 30_000);

  test('平台块对非法 url / sha256 / 空列表 fail-closed', () => {
    const ok = {
      os: 'macos',
      arch: 'arm',
      url: 'https://x.example/a.tgz',
      sha256: 'b'.repeat(64),
    } as const;
    expect(() => renderPlatformSourceLines([], '1.0.0')).toThrow(/不能为空/);
    expect(() => renderPlatformSourceLines([ok], '1"; x')).toThrow(/版本号/);
    expect(() =>
      renderPlatformSourceLines([{ ...ok, sha256: 'zz' }], '1.0.0'),
    ).toThrow(/sha256/);
    expect(() =>
      renderPlatformSourceLines(
        [{ ...ok, url: 'https://x.example/a"\nsystem("id")' }],
        '1.0.0',
      ),
    ).toThrow(/url/);
    expect(renderPlatformSourceLines([ok], '1.0.0').join('\n')).toContain(
      'on_macos do',
    );
  });
});

describe('resolveOfflineBundleFormulaSpec 原生包按平台编排 (dry-run)', () => {
  test('一个平台一个资产, 只下载一次 npm 包, 各平台 sha 不同', async () => {
    const npmTgz = cleanPackage(newTmp('hb-native-orch-'));
    const sri = `sha512-${createHash('sha512').update(npmTgz).digest('base64')}`;
    let tarballFetches = 0;
    const installed: string[] = [];
    const mockFetch = async (input: string | URL): Promise<Response> => {
      const url = String(input);
      if (url.endsWith('/latest') || url.endsWith('/1.0.0')) {
        return new Response(
          JSON.stringify({
            name: '@iyowei/watermark-cli',
            version: '1.0.0',
            dist: {
              tarball:
                'https://registry.npmjs.org/@iyowei/watermark-cli/-/watermark-cli-1.0.0.tgz',
              integrity: sri,
            },
          }),
          { status: 200 },
        );
      }
      if (url.includes('watermark-cli-1.0.0.tgz')) {
        tarballFetches += 1;
        return new Response(npmTgz, { status: 200 });
      }
      return new Response('not found', { status: 404 });
    };
    const spec = await resolveOfflineBundleFormulaSpec(WATERMARK_CLI, {
      registry: 'https://registry.npmjs.org',
      releaseRepo: 'iyowei/clis',
      uploadToRelease: false,
      logFn: () => {},
      fetchFn: mockFetch as never,
      installDepsFn: (dir, reg, target) => {
        installed.push(platformAssetSuffix(target!));
        fakeInstall(dir, reg, target);
      },
    });
    expect(tarballFetches).toBe(1);
    expect(installed).toEqual([
      'darwin-arm64',
      'darwin-x64',
      'linux-x64',
      'linux-arm64',
    ]);
    expect(spec.platformAssets).toHaveLength(4);
    expect(new Set(spec.platformAssets!.map((a) => a.sha256)).size).toBe(4);
    expect(spec.platformAssets!.map((a) => a.url.split('/').pop())).toEqual([
      'watermark-homebrew-1.0.0-darwin-arm64.tar.gz',
      'watermark-homebrew-1.0.0-darwin-x64.tar.gz',
      'watermark-homebrew-1.0.0-linux-x64.tar.gz',
      'watermark-homebrew-1.0.0-linux-arm64.tar.gz',
    ]);
  });
});

describe('tools.manifest.json nativeScopes 校验', () => {
  const base = JSON.parse(
    readFileSync(join(REPO_ROOT, 'tools.manifest.json'), 'utf8'),
  ) as { tools: Array<{ id: string; homebrew?: Record<string, unknown> }> };
  const withHomebrew = (homebrew: Record<string, unknown>) => {
    const copy = structuredClone(base);
    copy.tools.find((t) => t.id === 'watermark')!.homebrew = homebrew;
    return copy;
  };

  test('真实清单登记 watermark 为 offline-bundle + @img 并被发现', () => {
    const parsed = parseToolsManifest(structuredClone(base));
    const wm = parsed.tools.find((t) => t.id === 'watermark')!;
    expect(wm.homebrew).toMatchObject({
      bundleMode: 'offline-bundle',
      nativeScopes: ['@img'],
    });
    expect(
      discoverHomebrewClis(REPO_ROOT).find((c) => c.formula === 'watermark'),
    ).toMatchObject({
      bundleMode: 'offline-bundle',
      nativeScopes: ['@img'],
      runtimeDeps: ['sharp'],
    });
  });

  test('拒绝: 空数组 / 非 scope 字符串 / 非 offline-bundle 模式', () => {
    const d = 'High-performance image watermarking CLI';
    for (const hb of [
      { desc: d, bundleMode: 'offline-bundle', nativeScopes: [] },
      { desc: d, bundleMode: 'offline-bundle', nativeScopes: ['img'] },
      { desc: d, bundleMode: 'offline-bundle', nativeScopes: ['@img/../x'] },
      { desc: d, nativeScopes: ['@img'] },
      { desc: d, bundleMode: 'npm-tarball', nativeScopes: ['@img'] },
    ]) {
      expect(() => parseToolsManifest(withHomebrew(hb))).toThrow(
        /nativeScopes/,
      );
    }
  });
});

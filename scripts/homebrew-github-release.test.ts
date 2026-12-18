/**
 * GitHub Release `offline-bundle` 幂等资产复用、安全上传与 CLI 参数解析单测 (纯离线, 零外网)。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { createHash } from 'node:crypto';
import { rmSync } from 'node:fs';
import { gzipSync } from 'node:zlib';

import { parseHomebrewCliFlags } from './lib/homebrew-cli-args.ts';
import { computeSha256Hex } from './lib/homebrew-formula-core.ts';
import {
  downloadAndVerifyReleaseAsset,
  resolveOfflineBundleFormulaSpec,
  uploadGithubReleaseAsset,
} from './lib/homebrew-github-release.ts';
import { packDirectoryToDeterministicTarGz } from './lib/homebrew-tar.ts';
import {
  RIM_CLI_FIXTURE,
  createCleanPackageFixture,
  installMockPureJsDeps,
} from './lib/homebrew-test-fixtures.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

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

describe('homebrew-cli-args 参数解析', () => {
  test('正确解析 bundle / sync / release-repo 与非法子命令拒绝', () => {
    const flags = parseHomebrewCliFlags([
      'bundle',
      '--tool',
      'rim',
      '--out-dir',
      './out',
      '--from-local',
      '--offline-workspace-deps',
      '--release-repo',
      'iyowei/clis',
    ]);
    expect(flags).toMatchObject({
      subcommand: 'bundle',
      tool: 'rim',
      outDir: './out',
      fromLocal: true,
      offlineWorkspaceDeps: true,
      releaseRepo: 'iyowei/clis',
    });
    expect(() => parseHomebrewCliFlags(['unknown-cmd'])).toThrow(/未知子命令/);
  });
});

describe('homebrew-github-release 离线捆绑包资产复用与安全上传', () => {
  test('GitHub Release 已存在离线资产时幂等复用且下载不泄露 Authorization 头', async () => {
    const existingBytes = new Uint8Array(
      gzipSync(Buffer.from('existing-offline-bundle')),
    );
    const existingSha = computeSha256Hex(existingBytes);
    const assetUrl =
      'https://github.com/iyowei/clis/releases/download/%40iyowei%2Frim-cli%401.0.0/rim-homebrew-1.0.0.tar.gz';
    let installCalled = false;
    let downloadAuthHeader: string | null = null;

    const spec = await resolveOfflineBundleFormulaSpec(RIM_CLI_FIXTURE, {
      registry: 'https://registry.npmjs.org',
      releaseRepo: 'iyowei/clis',
      githubToken: 'ghp_secret_token_value',
      uploadToRelease: true,
      logFn: () => {},
      installDepsFn: () => {
        installCalled = true;
      },
      fetchFn: async (input, init) => {
        const url = String(input);
        if (url.endsWith('/latest')) {
          return new Response(
            JSON.stringify({
              name: '@iyowei/rim-cli',
              version: '1.0.0',
              dist: {
                tarball:
                  'https://registry.npmjs.org/@iyowei/rim-cli/-/rim-cli-1.0.0.tgz',
                shasum: '0'.repeat(40),
              },
            }),
            { status: 200 },
          );
        }
        if (url.includes('/releases/tags/')) {
          return new Response(
            JSON.stringify({
              id: 42,
              tag_name: '@iyowei/rim-cli@1.0.0',
              upload_url:
                'https://uploads.github.com/repos/iyowei/clis/releases/42/assets{?name,label}',
              assets: [
                {
                  id: 99,
                  name: 'rim-homebrew-1.0.0.tar.gz',
                  state: 'uploaded',
                  size: existingBytes.byteLength,
                  browser_download_url: assetUrl,
                  digest: `sha256:${existingSha}`,
                },
              ],
            }),
            { status: 200 },
          );
        }
        if (url === assetUrl) {
          downloadAuthHeader = new Headers(init?.headers).get('authorization');
          return new Response(existingBytes, { status: 200 });
        }
        return new Response('unexpected', { status: 500 });
      },
    });

    expect(installCalled).toBe(false);
    expect(downloadAuthHeader).toBeNull();
    expect(spec.tarballUrl).toBe(assetUrl);
    expect(spec.sha256).toBe(existingSha);
  });

  test('缺失资产时清理残缺 starter 资产并上传; dry-run 零写入且 SHA-256 一致', async () => {
    const { packageDir } = createCleanPackageFixture(newTmp('hb-gh-up-'), {
      withDeps: false,
    });
    const npmTgz = packDirectoryToDeterministicTarGz(packageDir, 'package');
    const npmSri = `sha512-${createHash('sha512').update(npmTgz).digest('base64')}`;
    const uploadedUrl =
      'https://github.com/iyowei/clis/releases/download/%40iyowei%2Frim-cli%401.0.0/rim-homebrew-1.0.0.tar.gz';
    const methods: Array<{ method: string; url: string }> = [];
    let uploadedBytes: Uint8Array | null = null;

    const mockFetch = async (
      input: string | URL,
      init?: RequestInit,
    ): Promise<Response> => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      methods.push({ method, url });
      if (url.endsWith('/latest')) {
        return new Response(
          JSON.stringify({
            name: '@iyowei/rim-cli',
            version: '1.0.0',
            dist: {
              tarball:
                'https://registry.npmjs.org/@iyowei/rim-cli/-/rim-cli-1.0.0.tgz',
              integrity: npmSri,
            },
          }),
          { status: 200 },
        );
      }
      if (url.endsWith('/rim-cli-1.0.0.tgz')) {
        return new Response(npmTgz, { status: 200 });
      }
      if (url.includes('/releases/tags/')) {
        return new Response(
          JSON.stringify({
            id: 77,
            tag_name: '@iyowei/rim-cli@1.0.0',
            upload_url:
              'https://uploads.github.com/repos/iyowei/clis/releases/77/assets{?name,label}',
            assets: [
              {
                id: 501,
                name: 'rim-homebrew-1.0.0.tar.gz',
                state: 'starter',
                size: 0,
                browser_download_url: uploadedUrl,
              },
            ],
          }),
          { status: 200 },
        );
      }
      if (method === 'DELETE' && url.endsWith('/releases/assets/501')) {
        return new Response(null, { status: 204 });
      }
      if (
        method === 'POST' &&
        url.startsWith(
          'https://uploads.github.com/repos/iyowei/clis/releases/77/assets',
        )
      ) {
        uploadedBytes = new Uint8Array(init?.body as Uint8Array);
        return new Response(
          JSON.stringify({
            id: 502,
            name: 'rim-homebrew-1.0.0.tar.gz',
            state: 'uploaded',
            size: uploadedBytes.byteLength,
            browser_download_url: uploadedUrl,
            digest: `sha256:${computeSha256Hex(uploadedBytes)}`,
          }),
          { status: 201 },
        );
      }
      return new Response('unexpected', { status: 500 });
    };

    const drySpec = await resolveOfflineBundleFormulaSpec(RIM_CLI_FIXTURE, {
      registry: 'https://registry.npmjs.org',
      releaseRepo: 'iyowei/clis',
      uploadToRelease: false,
      logFn: () => {},
      installDepsFn: (dir) => installMockPureJsDeps(dir),
      fetchFn: mockFetch,
    });
    expect(
      methods.some((m) => m.method === 'POST' || m.method === 'DELETE'),
    ).toBe(false);

    methods.length = 0;
    const realSpec = await resolveOfflineBundleFormulaSpec(RIM_CLI_FIXTURE, {
      registry: 'https://registry.npmjs.org',
      releaseRepo: 'iyowei/clis',
      githubToken: 'ghp_upload_secret',
      uploadToRelease: true,
      logFn: () => {},
      installDepsFn: (dir) => installMockPureJsDeps(dir),
      fetchFn: mockFetch,
    });
    expect(methods.some((m) => m.method === 'DELETE')).toBe(true);
    expect(methods.some((m) => m.method === 'POST')).toBe(true);
    expect(uploadedBytes).not.toBeNull();
    expect(realSpec.sha256).toBe(drySpec.sha256);
    expect(realSpec.tarballUrl).toBe(uploadedUrl);
  }, 30_000);
});

describe('homebrew-github-release 安全防线', () => {
  test('拒绝向非 uploads.github.com 发送凭据上传, 并在错误中脱敏 GITHUB_TOKEN', async () => {
    const bytes = new Uint8Array([1, 2, 3]);
    await expect(
      uploadGithubReleaseAsset({
        repo: 'iyowei/clis',
        release: {
          id: 1,
          tagName: '@iyowei/rim-cli@1.0.0',
          uploadUrl: 'https://evil.example.com/upload{?name}',
          assets: [],
        },
        assetName: 'rim-homebrew-1.0.0.tar.gz',
        tarGzBytes: bytes,
        expectedSha256: computeSha256Hex(bytes),
        token: 'ghp_super_secret_token',
        fetchTimeoutMs: 5_000,
        fetchFn: async () => new Response('nope', { status: 200 }),
      }),
    ).rejects.toThrow(/uploads\.github\.com/);

    await expect(
      uploadGithubReleaseAsset({
        repo: 'iyowei/clis',
        release: {
          id: 1,
          tagName: '@iyowei/rim-cli@1.0.0',
          uploadUrl:
            'https://uploads.github.com/repos/iyowei/clis/releases/1/assets{?name}',
          assets: [],
        },
        assetName: 'rim-homebrew-1.0.0.tar.gz',
        tarGzBytes: bytes,
        expectedSha256: computeSha256Hex(bytes),
        token: 'ghp_super_secret_token',
        fetchTimeoutMs: 5_000,
        fetchFn: async () =>
          new Response('denied for ghp_super_secret_token', { status: 403 }),
      }),
    ).rejects.toThrow(/denied for \*\*\*/);
  });

  test('downloadAndVerifyReleaseAsset 支持瞬态重试并拦截非 gzip 与截断下载', async () => {
    const validGz = new Uint8Array(gzipSync(Buffer.from('valid-bundle')));
    const validSha = computeSha256Hex(validGz);
    const asset = {
      id: 10,
      name: 'rim-homebrew-1.0.0.tar.gz',
      state: 'uploaded',
      size: validGz.byteLength,
      browserDownloadUrl:
        'https://github.com/iyowei/clis/releases/download/%40iyowei%2Frim-cli%401.0.0/rim-homebrew-1.0.0.tar.gz',
      digest: `sha256:${validSha}`,
    };

    let attempts = 0;
    const ok = await downloadAndVerifyReleaseAsset({
      asset,
      fetchTimeoutMs: 5_000,
      retryDelayMs: 0,
      sleepFn: async () => {},
      fetchFn: async () => {
        attempts += 1;
        return attempts === 1
          ? new Response('cdn blip', { status: 503 })
          : new Response(validGz, { status: 200 });
      },
    });
    expect(attempts).toBe(2);
    expect(ok.sha256).toBe(validSha);

    await expect(
      downloadAndVerifyReleaseAsset({
        asset: { ...asset, size: 10, digest: undefined },
        fetchTimeoutMs: 5_000,
        maxAttempts: 1,
        fetchFn: async () => new Response('<html>err!', { status: 200 }),
      }),
    ).rejects.toThrow(/gzip/);

    await expect(
      downloadAndVerifyReleaseAsset({
        asset,
        fetchTimeoutMs: 5_000,
        maxAttempts: 1,
        fetchFn: async () =>
          new Response(validGz.subarray(0, 4), { status: 200 }),
      }),
    ).rejects.toThrow(/体积不匹配/);
  });

  test('uploadGithubReleaseAsset 清理 starter 失败时中止、拒绝非 HTTPS 回链、脱敏网络异常且 waitTimeoutMs=0 不阻塞', async () => {
    const bytes = new Uint8Array(gzipSync(Buffer.from('bundle')));
    const sha = computeSha256Hex(bytes);
    const baseRelease = {
      id: 1,
      tagName: '@iyowei/rim-cli@1.0.0',
      uploadUrl:
        'https://uploads.github.com/repos/iyowei/clis/releases/1/assets{?name}',
      assets: [
        {
          id: 9,
          name: 'rim-homebrew-1.0.0.tar.gz',
          state: 'starter',
          size: 0,
          browserDownloadUrl: 'https://github.com/iyowei/clis/a.tar.gz',
        },
      ],
    };

    let postCalled = false;
    await expect(
      uploadGithubReleaseAsset({
        repo: 'iyowei/clis',
        release: baseRelease,
        assetName: 'rim-homebrew-1.0.0.tar.gz',
        tarGzBytes: bytes,
        expectedSha256: sha,
        token: 'ghp_tok_abc',
        fetchTimeoutMs: 5_000,
        fetchFn: async (_u, init) => {
          if (init?.method === 'POST') postCalled = true;
          return new Response('err', { status: 500 });
        },
      }),
    ).rejects.toThrow(/清理残缺 Release 资产.*500/);
    expect(postCalled).toBe(false);

    await expect(
      uploadGithubReleaseAsset({
        repo: 'iyowei/clis',
        release: { ...baseRelease, assets: [] },
        assetName: 'rim-homebrew-1.0.0.tar.gz',
        tarGzBytes: bytes,
        expectedSha256: sha,
        token: 'ghp_tok_abc',
        fetchTimeoutMs: 5_000,
        fetchFn: async () =>
          new Response(
            JSON.stringify({
              id: 2,
              name: 'rim-homebrew-1.0.0.tar.gz',
              state: 'uploaded',
              size: bytes.byteLength,
              browser_download_url: 'http://insecure.example/a.tar.gz',
            }),
            { status: 201 },
          ),
      }),
    ).rejects.toThrow(/HTTPS/);

    await expect(
      uploadGithubReleaseAsset({
        repo: 'iyowei/clis',
        release: { ...baseRelease, assets: [] },
        assetName: 'rim-homebrew-1.0.0.tar.gz',
        tarGzBytes: bytes,
        expectedSha256: sha,
        token: 'ghp_tok_abc',
        fetchTimeoutMs: 5_000,
        fetchFn: async () => {
          throw new Error('network failed with ghp_tok_abc');
        },
      }),
    ).rejects.toThrow(/network failed with \*\*\*/);

    let sleeps = 0;
    await expect(
      resolveOfflineBundleFormulaSpec(RIM_CLI_FIXTURE, {
        registry: 'https://registry.npmjs.org',
        releaseRepo: 'iyowei/clis',
        githubToken: 'ghp_tok_abc',
        uploadToRelease: true,
        waitTimeoutMs: 0,
        logFn: () => {},
        sleepFn: async () => {
          sleeps += 1;
        },
        fetchFn: async (input) => {
          if (String(input).endsWith('/latest')) {
            return new Response(
              JSON.stringify({
                name: '@iyowei/rim-cli',
                version: '1.0.0',
                dist: {
                  tarball:
                    'https://registry.npmjs.org/@iyowei/rim-cli/-/rim-cli-1.0.0.tgz',
                  shasum: '0'.repeat(40),
                },
              }),
              { status: 200 },
            );
          }
          return new Response('not found', { status: 404 });
        },
      }),
    ).rejects.toThrow(/等待 GitHub Release.*超时/);
    expect(sleeps).toBe(0);
  });
});

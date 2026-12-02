/**
 * Homebrew Formula 生成核心与 Ruby 语法/Shell 启动器契约单元测试 (纯离线, 零网络)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type DiscoveredHomebrewCli,
  buildNpmTarballUrl,
  computeSha256Hex,
  discoverHomebrewClis,
  renderHomebrewFormula,
  renderTapReadme,
  sanitizeFormulaDesc,
  toFormulaClassName,
} from './lib/homebrew-formula-core.ts';
import {
  compareSemverVersion,
  isVersionAtLeast,
  resolvePublishedFormulaSpec,
} from './lib/homebrew-npm-fetch.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

describe('homebrew-formula-core 纯函数契约', () => {
  test('toFormulaClassName 按 Homebrew 规范转换类名并拒绝非法标识', () => {
    expect(toFormulaClassName('fan')).toBe('Fan');
    expect(toFormulaClassName('sweep')).toBe('Sweep');
    expect(toFormulaClassName('create-clis')).toBe('CreateClis');
    expect(toFormulaClassName('foo@2')).toBe('FooAT2');
    expect(() => toFormulaClassName('--evil')).toThrow();
    expect(() => toFormulaClassName('')).toThrow();
  });

  test('sanitizeFormulaDesc 满足 <= 80 字符、纯 ASCII、无首冠词与无句末句点', () => {
    const desc = sanitizeFormulaDesc(
      'A fan CLI to control AppleSMC speeds. 中文描述补充。',
      'fan',
    );
    expect(desc.length).toBeLessThanOrEqual(80);
    expect(/[^\x20-\x7e]/.test(desc)).toBe(false);
    expect(desc.endsWith('.')).toBe(false);
    expect(/^a\s/i.test(desc)).toBe(false);
  });

  test('buildNpmTarballUrl 同时支持 scoped 与 unscoped 包名', () => {
    expect(buildNpmTarballUrl('@iyowei/fan-cli', '1.9.0')).toBe(
      'https://registry.npmjs.org/@iyowei/fan-cli/-/fan-cli-1.9.0.tgz',
    );
    expect(
      buildNpmTarballUrl(
        'create-clis',
        '1.11.2',
        'https://registry.npmmirror.com/',
      ),
    ).toBe(
      'https://registry.npmmirror.com/create-clis/-/create-clis-1.11.2.tgz',
    );
  });

  test('discoverHomebrewClis 自动纳入公开零依赖 CLI 并说明私有包与外部依赖包跳过原因', () => {
    const clis = discoverHomebrewClis(REPO_ROOT);
    const byName = new Map(clis.map((c) => [c.formula, c]));

    expect(byName.get('fan')?.eligible).toBe(true);
    expect(byName.get('fan')?.macosOnly).toBe(true);
    expect(byName.get('sweep')?.eligible).toBe(true);
    expect(byName.get('sweep')?.macosOnly).toBe(false);
    expect(byName.get('codd')?.eligible).toBe(true);

    const createClis = byName.get('create-clis');
    expect(createClis?.eligible).toBe(false);
    expect(createClis?.skipReason).toContain('运行期外部依赖');

    const wake = byName.get('wake');
    if (wake !== undefined && !wake.eligible) {
      expect(wake.skipReason).toContain('private: true');
    }
  });

  test('renderHomebrewFormula 产出含 bun 隔离包装、前置 -- 保护与 caveats 的 Ruby 公式', () => {
    const sha = computeSha256Hex(new TextEncoder().encode('sample-tarball'));
    const rb = renderHomebrewFormula({
      formula: 'fan',
      packageName: '@iyowei/fan-cli',
      version: '1.9.0',
      desc: 'Inspect and control Mac fan speeds via AppleSMC IOKit',
      homepage: 'https://github.com/iyowei/clis/tree/main/packages/fan-cli',
      tarballUrl:
        'https://registry.npmjs.org/@iyowei/fan-cli/-/fan-cli-1.9.0.tgz',
      sha256: sha,
      license: 'MIT',
      binRel: 'bin/fan.mjs',
      macosOnly: true,
      caveats: 'Line 1\n  fan auto && fan persist uninstall',
    });

    expect(rb).toContain('class Fan < Formula');
    expect(rb).toContain('depends_on "bun"');
    expect(rb).toContain('depends_on :macos');
    expect(rb).toContain('export CLIS_ENTRY_ARGV1="${CLIS_ENTRY_ARGV1:-$0}"');
    expect(rb).toContain('export CLIS_BUN_ISOLATED=1');
    expect(rb).toContain('set -- -- "$@"');
    expect(rb).toContain('--config="#{libexec}/bin/bunfig.toml" --no-env-file');
    expect(rb).toContain('def caveats');
    expect(rb).toContain('assert_equal version.to_s');
    expect(() =>
      renderHomebrewFormula({
        formula: 'fan',
        packageName: '@iyowei/fan-cli',
        version: '1.9.0',
        desc: 'desc',
        homepage: 'https://example.com',
        tarballUrl: 'https://example.com/a.tgz',
        sha256: 'not-a-sha256',
        license: 'MIT',
        binRel: 'bin/fan.mjs',
        macosOnly: true,
      }),
    ).toThrow();
  });

  test('renderTapReadme 列出全部公式安装命令与平台表', () => {
    const sha = 'a'.repeat(64);
    const md = renderTapReadme([
      {
        formula: 'sweep',
        packageName: '@iyowei/sweep-cli',
        version: '1.0.2',
        desc: 'Multi-toolchain workspace cleaner',
        homepage: 'https://github.com/iyowei/clis/tree/main/packages/sweep-cli',
        tarballUrl:
          'https://registry.npmjs.org/@iyowei/sweep-cli/-/sweep-cli-1.0.2.tgz',
        sha256: sha,
        license: 'MIT',
        binRel: 'bin/sweep.mjs',
        macosOnly: false,
      },
      {
        formula: 'fan',
        packageName: '@iyowei/fan-cli',
        version: '1.9.0',
        desc: 'Inspect and control Mac fan speeds',
        homepage: 'https://github.com/iyowei/clis/tree/main/packages/fan-cli',
        tarballUrl:
          'https://registry.npmjs.org/@iyowei/fan-cli/-/fan-cli-1.9.0.tgz',
        sha256: sha,
        license: 'MIT',
        binRel: 'bin/fan.mjs',
        macosOnly: true,
      },
    ]);
    expect(md).toContain(
      'Official Homebrew tap for tools published by [iyowei](https://github.com/iyowei).',
    );
    expect(md).toContain('brew tap iyowei/tap');
    expect(md).toContain('brew install iyowei/tap/fan');
    expect(md).toContain('brew install iyowei/tap/sweep');
    expect(md).toContain(
      '| [`fan`](https://github.com/iyowei/clis/tree/main/packages/fan-cli) | `1.9.0` | macOS |',
    );
    expect(md).toContain(
      '| [`sweep`](https://github.com/iyowei/clis/tree/main/packages/sweep-cli) | `1.0.2` | macOS / Linux |',
    );
  });

  test('所有符合资格的工作区 CLI 离线生成的 Formula 均通过 ruby -c 语法校验 (宿主机有 ruby 时)', () => {
    const probe = spawnSync('ruby', ['--version'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 20_000,
    });
    if (probe.error !== undefined || probe.status !== 0) return;

    const tmpRoot = makeTmpRoot('homebrew-ruby-check-');
    try {
      const eligible = discoverHomebrewClis(REPO_ROOT).filter(
        (c) => c.eligible,
      );
      expect(eligible.length).toBeGreaterThanOrEqual(3);
      for (const cli of eligible) {
        const rb = renderHomebrewFormula({
          formula: cli.formula,
          packageName: cli.packageName,
          version: cli.workspaceVersion,
          desc: cli.desc,
          homepage: cli.homepage,
          tarballUrl: buildNpmTarballUrl(cli.packageName, cli.workspaceVersion),
          sha256: '0'.repeat(64),
          license: cli.license,
          binRel: cli.binRel,
          macosOnly: cli.macosOnly,
          ...(cli.caveats !== undefined ? { caveats: cli.caveats } : {}),
          testHelpMatch: cli.testHelpMatch,
        });
        const filePath = join(tmpRoot, `${cli.formula}.rb`);
        writeFileSync(filePath, rb, 'utf8');
        const check = spawnSync('ruby', ['-c', filePath], {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        });
        expect(check.status, `${cli.formula}.rb: ${check.stderr}`).toBe(0);
      }
    } finally {
      rmSync(tmpRoot, { recursive: true, force: true });
    }
  });
});

describe('homebrew-npm-fetch CDN 缓存穿透与新版可见性屏障', () => {
  const sampleCli: DiscoveredHomebrewCli = {
    formula: 'fan',
    packageName: '@iyowei/fan-cli',
    dir: 'packages/fan-cli',
    workspaceVersion: '1.10.0',
    binRel: 'bin/fan.mjs',
    license: 'MIT',
    desc: 'Inspect and control Mac fan speeds via AppleSMC IOKit',
    homepage: 'https://github.com/iyowei/clis/tree/main/packages/fan-cli',
    macosOnly: true,
    testHelpMatch: 'Usage',
    eligible: true,
  };
  const tgzBytes = new TextEncoder().encode('fake-fan-1.10.0-tgz');
  const tgzSha512 = `sha512-${createHash('sha512').update(tgzBytes).digest('base64')}`;
  const tgzSha256 = computeSha256Hex(tgzBytes);
  const metaJson = (version: string): string =>
    JSON.stringify({
      name: '@iyowei/fan-cli',
      version,
      dist: {
        tarball: `https://registry.npmjs.org/@iyowei/fan-cli/-/fan-cli-${version}.tgz`,
        integrity: tgzSha512,
      },
    });

  test('compareSemverVersion 与 isVersionAtLeast 正确处理标准版与预发布版', () => {
    expect(compareSemverVersion('1.9.0', '1.10.0')).toBe(-1);
    expect(compareSemverVersion('1.10.0', '1.10.0')).toBe(0);
    expect(compareSemverVersion('1.10.0', '1.10.0-rc.1')).toBe(1);
    expect(isVersionAtLeast('1.10.0', '1.10.0')).toBe(true);
    expect(isVersionAtLeast('1.11.0', '1.10.0')).toBe(true);
    expect(isVersionAtLeast('1.9.0', '1.10.0')).toBe(false);
  });

  test('/latest 命中旧 CDN 缓存 (1.9.0) 时立即直查精确版本 /1.10.0 并校验 tarball', async () => {
    const requested: string[] = [];
    let sleeps = 0;
    const spec = await resolvePublishedFormulaSpec(sampleCli, {
      registry: 'https://registry.npmjs.org',
      waitTimeoutMs: 30_000,
      sleepFn: async () => {
        sleeps += 1;
      },
      fetchFn: async (input) => {
        const url = String(input);
        requested.push(url);
        if (url.endsWith('/latest')) {
          return new Response(metaJson('1.9.0'), { status: 200 });
        }
        if (url.endsWith('/1.10.0')) {
          return new Response(metaJson('1.10.0'), { status: 200 });
        }
        if (url.endsWith('/fan-cli-1.10.0.tgz')) {
          return new Response(tgzBytes, { status: 200 });
        }
        return new Response('not found', { status: 404 });
      },
    });
    expect(spec.version).toBe('1.10.0');
    expect(spec.sha256).toBe(tgzSha256);
    expect(sleeps).toBe(0);
    expect(requested.some((u) => u.endsWith('/1.10.0'))).toBe(true);
  });

  test('元数据 404 与 tarball 503 短暂传播延迟时自动退避重试直至可见', async () => {
    let now = 0;
    let round = 0;
    const logs: string[] = [];
    const spec = await resolvePublishedFormulaSpec(sampleCli, {
      registry: 'https://registry.npmjs.org',
      waitTimeoutMs: 60_000,
      retryIntervalMs: 5_000,
      nowFn: () => now,
      sleepFn: async (ms) => {
        now += ms;
      },
      logFn: (l) => logs.push(l),
      fetchFn: async (input) => {
        const url = String(input);
        if (url.endsWith('/latest')) {
          round += 1;
          return new Response(metaJson('1.9.0'), { status: 200 });
        }
        if (url.endsWith('/1.10.0')) {
          return round === 1
            ? new Response('not found', { status: 404 })
            : new Response(metaJson('1.10.0'), { status: 200 });
        }
        if (url.endsWith('/fan-cli-1.10.0.tgz')) {
          return round === 2
            ? new Response('edge warming', { status: 503 })
            : new Response(tgzBytes, { status: 200 });
        }
        return new Response('unexpected', { status: 500 });
      },
    });
    expect(spec.version).toBe('1.10.0');
    expect(round).toBe(3);
    expect(logs.length).toBe(2);
  });

  test('超时仍仅见旧版本时显式抛错失败; --allow-stale 可显式放行旧 /latest', async () => {
    let now = 0;
    const staleFetch = async (input: string | URL): Promise<Response> => {
      const url = String(input);
      if (url.endsWith('/latest')) {
        return new Response(metaJson('1.9.0'), { status: 200 });
      }
      if (url.endsWith('/fan-cli-1.9.0.tgz')) {
        return new Response(tgzBytes, { status: 200 });
      }
      return new Response('not found', { status: 404 });
    };

    await expect(
      resolvePublishedFormulaSpec(sampleCli, {
        registry: 'https://registry.npmjs.org',
        waitTimeoutMs: 10_000,
        retryIntervalMs: 5_000,
        nowFn: () => now,
        sleepFn: async (ms) => {
          now += ms;
        },
        logFn: () => {},
        fetchFn: staleFetch,
      }),
    ).rejects.toThrow('等待 npm 发布可见超时');

    const allowed = await resolvePublishedFormulaSpec(sampleCli, {
      registry: 'https://registry.npmjs.org',
      requireWorkspaceVersion: false,
      fetchFn: staleFetch,
    });
    expect(allowed.version).toBe('1.9.0');
  });
});

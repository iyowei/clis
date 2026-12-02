/**
 * Homebrew Formula 生成核心与 Ruby 语法/Shell 启动器契约单元测试 (纯离线, 零网络)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  buildNpmTarballUrl,
  computeSha256Hex,
  discoverHomebrewClis,
  renderHomebrewFormula,
  renderTapReadme,
  sanitizeFormulaDesc,
  toFormulaClassName,
} from './lib/homebrew-formula-core.ts';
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

import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { resolvePublishedFormulaSpec } from './lib/homebrew-npm-fetch.ts';
import {
  type LauncherSpec,
  expectedLauncherFiles,
} from './lib/launcher-template.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_PS1 = join(REPO_ROOT, 'install.ps1');

describe('R21 安装器、启动器与脚本纵深防线 (静态不变量)', () => {
  test('R21-B04/B05/B06/NB01: install.ps1、单包 install.sh 与启动器模板满足隔离与防竞态约束', () => {
    const psSrc = readFileSync(INSTALL_PS1, 'utf8');
    expect(psSrc).toContain("$stagingShell = ''");
    expect(psSrc).toContain(
      "[Environment]::SetEnvironmentVariable($k, [NullString]::Value, 'Process')",
    );
    expect(psSrc).toContain(
      "[Environment]::SetEnvironmentVariable($k, $savedDepEnv[$k], 'Process')",
    );
    expect(psSrc).toContain(
      'bun_options$|bun_inspect_preload$|node_options$|node_tls_reject_unauthorized$',
    );
    expect(psSrc).toContain('set "BUN_OPTIONS="');
    expect(psSrc).toContain('set "BUN_INSPECT_PRELOAD="');
    expect(psSrc).toContain('isSafeRegistrySpec');

    const manifest = JSON.parse(
      readFileSync(join(REPO_ROOT, 'tools.manifest.json'), 'utf8'),
    ) as { tools: Array<{ cliDir: string; runtime?: string }> };
    for (const tool of manifest.tools) {
      if (tool.runtime === 'native-binary') continue;
      const shWrapper = readFileSync(
        join(REPO_ROOT, tool.cliDir, 'install.sh'),
        'utf8',
      );
      expect(shWrapper).toContain(
        '_tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/clis-${TOOL}.XXXXXX")',
      );
      expect(shWrapper).toContain('chmod 700 "$_tmp_dir"');
      expect(shWrapper).not.toContain('_hdr="${_tmp}.hdr"');
    }

    const spec: LauncherSpec = {
      pkgName: '@iyowei/sweep-cli',
      pkgDir: 'packages/sweep-cli',
      binName: 'sweep',
      cliFile: 'cli.js',
      sourceFallback: true,
    };
    const files = new Map(
      expectedLauncherFiles(spec).map((f) => [f.relPath, f.content]),
    );
    expect(files.get('bin/sweep')).toContain(
      'unset BUN_OPTIONS BUN_INSPECT_PRELOAD',
    );
    expect(files.get('bin/sweep.cmd')).toContain(
      'if defined IS_BUN set "BUN_OPTIONS="',
    );
    expect(files.get('bin/sweep.cmd')).toContain(
      'if defined IS_BUN set "BUN_INSPECT_PRELOAD="',
    );
    expect(files.get('bin/sweep.mjs')).toContain('stripUnsafeBunEnv');
  });

  test('R21-NB04: homebrew-npm-fetch 拒绝 HTTPS 降级与 homebrew-formula 拒绝含 .. 的 --tap-repo', async () => {
    await expect(
      resolvePublishedFormulaSpec(
        {
          formula: 'sweep',
          packageName: '@iyowei/sweep-cli',
          dir: 'packages/sweep-cli',
          workspaceVersion: '1.0.0',
          binRel: 'bin/sweep.mjs',
          license: 'MIT',
          desc: 'test',
          homepage: 'https://example.com',
          macosOnly: false,
          testHelpMatch: 'Usage',
          eligible: true,
        },
        {
          registry: 'https://registry.npmjs.org',
          waitTimeoutMs: 0,
          fetchFn: async () =>
            new Response(
              JSON.stringify({
                version: '1.0.0',
                dist: {
                  tarball: 'http://downgrade.example/sweep-1.0.0.tgz',
                  shasum: 'a'.repeat(40),
                },
              }),
              { status: 200, headers: { 'content-type': 'application/json' } },
            ),
        },
      ),
    ).rejects.toThrow(/HTTPS/);

    const res = spawnSync(
      process.execPath,
      [
        join(REPO_ROOT, 'scripts', 'homebrew-formula.ts'),
        'sync',
        '--tap-repo',
        '../evil',
      ],
      { encoding: 'utf8' },
    );
    expect(res.status).not.toBe(0);
    expect(`${res.stdout}\n${res.stderr}`).toContain('--tap-repo');
  });
});

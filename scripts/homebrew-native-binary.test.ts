/**
 * Native-binary Rust CLI (m3f) Homebrew Formula & tools.manifest.json 契约测试 (纯离线)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  discoverHomebrewClis,
  renderHomebrewFormula,
} from './lib/homebrew-formula-core.ts';
import { buildFormulaSpec } from './lib/homebrew-npm-fetch.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import { isNativeBinaryTool, loadToolsManifest } from './lib/tools-manifest.ts';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

describe('native-binary Homebrew Formula (m3f)', () => {
  test('discoverHomebrewClis 发现 native-binary 工具 m3f 且 buildFormulaSpec 透传 runtime', () => {
    const all = discoverHomebrewClis(REPO_ROOT);
    const hit = all.find((c) => c.formula === 'm3f');
    expect(hit).toBeDefined();
    expect(hit!.runtime).toBe('native-binary');
    expect(hit!.caveats).toContain('brew install --cask bambu-studio');
    const spec = buildFormulaSpec(
      hit!,
      hit!.workspaceVersion,
      'https://github.com/iyowei/clis/releases/download/m3f@v0.1.0/m3f-0.1.0-aarch64-apple-darwin.tar.gz',
      'a'.repeat(64),
    );
    expect(spec.runtime).toBe('native-binary');

    const gen = spawnSync(
      process.execPath,
      [
        join(REPO_ROOT, 'scripts/homebrew-formula.ts'),
        'generate',
        '--tool',
        'm3f',
        '--from-local',
        ...(process.platform !== 'win32' ? ['--verify-ruby'] : []),
      ],
      { cwd: REPO_ROOT, encoding: 'utf8', timeout: 20_000 },
    );
    expect(gen.status, gen.stderr).toBe(0);
    expect(gen.stdout).toContain('class M3f < Formula');
    expect(gen.stdout).toContain('on_macos do');
    expect(gen.stdout).toContain('on_linux do');
    expect(gen.stdout).toContain('bin.install "m3f"');
    expect(gen.stdout).not.toContain('depends_on "bun"');
    expect(gen.stdout).toContain('brew install --cask bambu-studio');
  }, 30_000);

  test('tools.manifest.json 中 m3f 声明 native-binary 与 bambu-studio caveats 且渲染通过 ruby -c', () => {
    const manifest = loadToolsManifest(REPO_ROOT);
    const m3f = manifest.tools.find((t) => t.id === 'm3f');
    expect(m3f).toBeDefined();
    expect(isNativeBinaryTool(m3f!)).toBe(true);
    expect(m3f!.homebrew?.caveats).toContain(
      'brew install --cask bambu-studio',
    );

    const rb = renderHomebrewFormula({
      formula: m3f!.bin,
      packageName: m3f!.package,
      version: '0.1.0',
      desc: m3f!.homebrew!.desc,
      homepage: 'https://github.com/iyowei/clis/tree/main/packages/m3f',
      tarballUrl:
        'https://github.com/iyowei/clis/releases/download/m3f@v0.1.0/m3f-0.1.0-aarch64-apple-darwin.tar.gz',
      sha256: 'a'.repeat(64),
      license: 'MIT',
      binRel: 'm3f',
      macosOnly: false,
      runtime: 'native-binary',
      caveats: m3f!.homebrew!.caveats,
    });
    expect(rb).toContain('class M3f < Formula');
    expect(rb).not.toContain('depends_on "bun"');
    expect(rb).toContain('bin.install "m3f"');
    expect(rb).toContain('brew install --cask bambu-studio');

    if (process.platform !== 'win32') {
      const tmp = makeTmpRoot('m3f-rb-');
      try {
        const rbPath = join(tmp, 'm3f.rb');
        writeFileSync(rbPath, rb, 'utf8');
        const check = spawnSync('ruby', ['-c', rbPath], { encoding: 'utf8' });
        expect(check.status).toBe(0);
      } finally {
        rmSync(tmp, { recursive: true, force: true });
      }
    }
  });
});

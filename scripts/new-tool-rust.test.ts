/**
 * `scripts/new-tool.ts` (`--lang rust`) 与 `scripts/lib/new-tool-rust-template.ts` 深度回归单测:
 * 1. 语言参数协商与校验 (`parseToolLang` / `--lang ts|rust`);
 * 2. `--dry-run` 零写盘预览与隔离模拟仓全量生成 (`Cargo.toml`、`tools.manifest.json`、`install.{sh,ps1}`、根索引);
 * 3. 真编译并执行 `cargo clippy --all-targets -- -D warnings` 与 `cargo test`, 实证模板零告警且全部契约单测全绿。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  accessSync,
  constants,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';

import { insertCargoWorkspaceMember } from './lib/new-tool-root-sync.ts';
import {
  TOOLS_MANIFEST_FILENAME,
  loadToolsManifest,
} from './lib/tools-manifest.ts';
import {
  buildNewToolSpec,
  parseToolLang,
  scaffoldNewTool,
} from './new-tool.ts';
import { syncTools } from './sync-tools.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const tmpDirs: string[] = [];

afterEach(() => {
  for (const dir of tmpDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 20_000);

function makeMockRustRepo(): string {
  const root = mkdtempSync(join(tmpdir(), 'new-tool-rust-'));
  tmpDirs.push(root);
  writeFileSync(
    join(root, 'package.json'),
    JSON.stringify({ name: 'mock-clis', workspaces: ['packages/*'] }, null, 2),
  );
  writeFileSync(
    join(root, 'Cargo.toml'),
    [
      '[workspace]',
      'resolver = "2"',
      'members = []',
      '',
      '[workspace.package]',
      'edition = "2024"',
      'license = "MIT"',
      'repository = "https://github.com/iyowei/clis"',
      'authors = ["iTonyYo <https://github.com/iTonyYo>"]',
      '',
      '[workspace.lints.rust]',
      'unsafe_op_in_unsafe_fn = "deny"',
      '',
      '[workspace.lints.clippy]',
      'all = { level = "warn", priority = -1 }',
      '',
    ].join('\n'),
  );
  writeFileSync(join(root, 'LICENSE'), 'MIT\n');
  mkdirSync(join(root, 'docs'), { recursive: true });
  writeFileSync(
    join(root, TOOLS_MANIFEST_FILENAME),
    JSON.stringify(
      {
        schemaVersion: 1,
        repo: 'iyowei/clis',
        defaultBranch: 'main',
        tools: [],
      },
      null,
      2,
    ),
  );
  for (const rel of [
    'install.sh',
    'install.ps1',
    'README.md',
    'README.zh-CN.md',
    'CONTRIBUTING.md',
    'CONTRIBUTING.zh-CN.md',
    'docs/README.md',
    '.prettierrc',
  ]) {
    writeFileSync(join(root, rel), readFileSync(join(REPO_ROOT, rel), 'utf8'));
  }
  return root;
}

describe('new-tool Rust CLI scaffold (--lang rust)', () => {
  test('parseToolLang accepts ts/rust aliases and rejects invalid values', () => {
    expect(parseToolLang('ts')).toBe('ts');
    expect(parseToolLang('TypeScript')).toBe('ts');
    expect(parseToolLang('bun')).toBe('ts');
    expect(parseToolLang('rust')).toBe('rust');
    expect(parseToolLang('rs')).toBe('rust');
    expect(() => parseToolLang('python')).toThrow();
  });

  test('insertCargoWorkspaceMember appends member cleanly for both inline and empty lists', () => {
    const empty = '[workspace]\nmembers = []\n';
    expect(insertCargoWorkspaceMember(empty, 'packages/bolt')).toContain(
      'members = ["packages/bolt"]',
    );

    const inline = '[workspace]\nmembers = ["packages/snap", "packages/m3f"]\n';
    const next = insertCargoWorkspaceMember(inline, 'packages/bolt');
    expect(next).toContain(
      'members = ["packages/snap", "packages/m3f", "packages/bolt"]',
    );
    expect(insertCargoWorkspaceMember(next, 'packages/bolt')).toBe(next);
  });

  test('dry-run previews Rust crate files without mutating disk', () => {
    const root = makeMockRustRepo();
    const res = scaffoldNewTool({
      name: 'bolt',
      lang: 'rust',
      root,
      descZh: '高速文件校验工具',
      descEn: 'Fast file checksum CLI',
      dryRun: true,
    });
    expect(res.spec.lang).toBe('rust');
    expect(res.spec.cliDir).toBe('packages/bolt');
    expect(res.spec.apiDir).toBeUndefined();
    expect(res.createdFiles).toContain('packages/bolt/Cargo.toml');
    expect(res.createdFiles).toContain('packages/bolt/src/cache.rs');
    expect(res.createdFiles).toContain('packages/bolt/src/cli/ui.rs');
    expect(res.createdFiles).toContain(
      'packages/bolt/scripts/verify-release.sh',
    );
    expect(res.updatedFiles).toContain('Cargo.toml');
    expect(res.updatedFiles).toContain(TOOLS_MANIFEST_FILENAME);
    expect(existsSync(join(root, 'packages/bolt'))).toBe(false);
  });

  test('scaffolds, syncs workspace/manifest/installers, and passes real cargo clippy + cargo test', () => {
    const root = makeMockRustRepo();
    const spec = buildNewToolSpec(
      {
        name: 'bolt',
        lang: 'rust',
        descZh: '高速文件校验工具',
        descEn: 'Fast file checksum CLI',
      },
      'iyowei/clis',
    );
    expect(spec.single).toBe(true);

    const res = scaffoldNewTool({
      name: 'bolt',
      lang: 'rust',
      root,
      descZh: '高速文件校验工具',
      descEn: 'Fast file checksum CLI',
    });

    // 1. Cargo.toml updated
    const cargoText = readFileSync(join(root, 'Cargo.toml'), 'utf8');
    expect(cargoText).toContain('"packages/bolt"');

    // 2. tools.manifest.json emits clean native-binary entry without entryFile/distFile
    const rawManifest = readFileSync(
      join(root, TOOLS_MANIFEST_FILENAME),
      'utf8',
    );
    expect(rawManifest).toContain('"runtime": "native-binary"');
    expect(rawManifest).not.toContain('"entryFile"');
    expect(rawManifest).not.toContain('"distFile"');
    const loaded = loadToolsManifest(root);
    expect(loaded.tools.find((t) => t.id === 'bolt')?.runtime).toBe(
      'native-binary',
    );

    // 3. syncTools check passes cleanly
    const syncCheck = syncTools({ root, checkOnly: true });
    expect(syncCheck.errors).toEqual([]);
    expect(syncCheck.drifted).toEqual([]);
    expect(existsSync(join(root, 'packages/bolt/install.sh'))).toBe(true);
    expect(existsSync(join(root, 'packages/bolt/install.ps1'))).toBe(true);

    // 4. README contract: zero relative links & zero full-width Chinese punctuation
    const readmeEn = readFileSync(
      join(root, 'packages/bolt/README.md'),
      'utf8',
    );
    const readmeZh = readFileSync(
      join(root, 'packages/bolt/README.zh-CN.md'),
      'utf8',
    );
    expect(readmeEn).not.toMatch(/\]\(\.\.?\//);
    expect(readmeZh).not.toMatch(/\]\(\.\.?\//);
    expect(readmeZh).not.toMatch(/[，：；（）—]/);

    // 5. verify-release.sh executable on POSIX
    if (process.platform !== 'win32') {
      expect(() => {
        accessSync(
          join(root, 'packages/bolt/scripts/verify-release.sh'),
          constants.X_OK,
        );
      }).not.toThrow();
    }

    // 6. Real Rust compile + clippy -D warnings + integration contract tests
    // Derive real CARGO_HOME / RUSTUP_HOME from cargo binary path when HOME is isolated by ci.ts!
    const cargoBin = Bun.which('cargo');
    if (cargoBin !== null) {
      const cargoParent = dirname(dirname(cargoBin));
      const derivedCargoHome =
        basename(cargoParent) === '.cargo' ? cargoParent : undefined;
      const derivedRustupHome =
        derivedCargoHome !== undefined
          ? join(dirname(derivedCargoHome), '.rustup')
          : undefined;
      const cargoEnv: NodeJS.ProcessEnv = {
        ...process.env,
        ...(process.env.CARGO_HOME === undefined &&
        derivedCargoHome !== undefined
          ? { CARGO_HOME: derivedCargoHome }
          : {}),
        ...(process.env.RUSTUP_HOME === undefined &&
        derivedRustupHome !== undefined &&
        existsSync(derivedRustupHome)
          ? { RUSTUP_HOME: derivedRustupHome }
          : {}),
      };
      writeFileSync(
        join(root, 'Cargo.lock'),
        readFileSync(join(REPO_ROOT, 'Cargo.lock'), 'utf8'),
      );
      const clippy = spawnSync(
        cargoBin,
        ['clippy', '--all-targets', '--', '-D', 'warnings'],
        {
          cwd: root,
          env: cargoEnv,
          encoding: 'utf8',
          timeout: 120_000,
        },
      );
      expect(clippy.status, `clippy failed:\n${clippy.stderr}`).toBe(0);

      const cargoTest = spawnSync(cargoBin, ['test'], {
        cwd: root,
        env: cargoEnv,
        encoding: 'utf8',
        timeout: 120_000,
      });
      expect(
        cargoTest.status,
        `cargo test failed:\n${cargoTest.stdout}\n${cargoTest.stderr}`,
      ).toBe(0);
      expect(cargoTest.stdout).toContain(
        'cli_contracts_version_help_doctor_cache_lang_and_errors ... ok',
      );
    }
    expect(res.createdFiles.length).toBeGreaterThanOrEqual(14);
  }, 120_000);
});

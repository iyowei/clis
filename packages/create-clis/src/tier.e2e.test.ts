/**
 * 档位裁剪 · 真实模板端到端验证: 取 `buildTemplate` 真实产物逐档 (`standard` / `core`)
 * 裁剪, 校验文件/目录删除面、`docs/designs/README.md` 联动替换以及 `scripts/ci.ts --help` 实物运行结果。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';

import { makeTmpRoot } from '../../../scripts/lib/tmp-root.ts';
import { ORIGINAL, buildTemplate } from '../scripts/build-template.ts';
import { REPO_ROOT } from '../scripts/template-manifest.ts';
import { pruneTemplate, removeRulesFor } from './tier.ts';

const TIMEOUT_MS = 90_000;
const SUBPROCESS_TIMEOUT_MS = 30_000;
const RM_OPTS = {
  recursive: true,
  force: true,
  maxRetries: 5,
  retryDelay: 100,
};

const createdRoots: string[] = [];
afterEach(() => {
  for (const root of createdRoots.splice(0)) {
    rmSync(root, RM_OPTS);
  }
}, TIMEOUT_MS);

/** 在生成/裁剪后的模板目录中执行 Bun 脚本子进程 (隔离 stdin + 显式超时) */
const runBunScript = (cwd: string, scriptAndArgs: string[]) =>
  spawnSync(process.execPath, scriptAndArgs, {
    cwd,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: SUBPROCESS_TIMEOUT_MS,
  });

const runCi = (cwd: string, args: string[]) =>
  runBunScript(cwd, ['scripts/ci.ts', ...args]);

const formatSubprocDiag = (res: ReturnType<typeof runCi>): string =>
  `status=${String(res.status)} signal=${String(res.signal)} error=${res.error?.message ?? 'none'} stderr=${res.stderr}`;

/** 真实模板副本: buildTemplate 产物整棵拷一份 (每档一份, 互不干扰) */
const buildTemplateCopy = (root: string, label: string): string => {
  const source = join(root, 'template');
  if (!existsSync(join(source, 'scripts/ci.ts'))) {
    buildTemplate({ repoRoot: REPO_ROOT, outDir: source, original: ORIGINAL });
  }
  const copy = join(root, label);
  cpSync(source, copy, { recursive: true });
  return copy;
};

const ROOT_CONFIG_CARRIERS: readonly string[] = [
  'tsconfig.json',
  '.oxlintrc.json',
  '.prettierignore',
  'bunfig.toml',
  '.gitignorerc.json',
  '_gitignore',
];

function expectCleanRootConfigs(dir: string): void {
  for (const rel of ROOT_CONFIG_CARRIERS) {
    const text = readFileSync(join(dir, rel), 'utf8');
    expect(text, `${rel} 不得残留 scripts/conformance/`).not.toContain(
      'scripts/conformance/',
    );
  }
}

function assertStandardTier(standardDir: string): void {
  expect(existsSync(join(standardDir, 'scripts/conformance'))).toBe(false);
  expect(existsSync(join(standardDir, 'docs/conformance'))).toBe(false);
  expect(existsSync(join(standardDir, 'packages/{{NAME}}/docs'))).toBe(false);
  expectCleanRootConfigs(standardDir);
  expect(existsSync(join(standardDir, 'docs/designs/tech-debt.md'))).toBe(true);
  expect(
    readFileSync(join(standardDir, 'docs/designs/README.md'), 'utf8'),
  ).toContain('[技术债登记](tech-debt.md)');
  expect(
    existsSync(join(standardDir, 'scripts/lint-dependency-direction.ts')),
  ).toBe(true);
  expect(existsSync(join(standardDir, 'packages/{{NAME}}/src/index.ts'))).toBe(
    true,
  );
  expect(
    existsSync(join(standardDir, 'packages/{{NAME}}-cli/src/cli.ts')),
  ).toBe(true);
  const stdCiYml = readFileSync(
    join(standardDir, '.github/workflows/ci.yml'),
    'utf8',
  );
  const stdRelYml = readFileSync(
    join(standardDir, '.github/workflows/release.yml'),
    'utf8',
  );
  expect(stdCiYml).not.toMatch(/conformance/i);
  expect(stdRelYml).not.toMatch(/conformance/i);
  expect(stdRelYml).toContain('uses: ./.github/workflows/ci.yml');
  expect(stdRelYml).toContain('needs: checks');
  expect(readFileSync(join(standardDir, 'scripts/ci.ts'), 'utf8')).not.toMatch(
    /conformance/i,
  );
  const stdHelp = runCi(standardDir, ['--help']);
  expect(stdHelp.status, formatSubprocDiag(stdHelp)).toBe(0);
  expect(stdHelp.stdout).toContain('lint:deps');
  expect(stdHelp.stdout).not.toContain('--conformance');
  const stdConf = runCi(standardDir, ['--conformance']);
  expect(stdConf.status, formatSubprocDiag(stdConf)).toBe(2);
  expect(stdConf.stderr).toContain('--conformance');
  const stdPlatform = runBunScript(standardDir, [
    'scripts/lint-cross-platform.ts',
  ]);
  expect(stdPlatform.status, formatSubprocDiag(stdPlatform)).toBe(0);
}

function assertCoreTier(coreDir: string): void {
  expect(existsSync(join(coreDir, 'scripts/conformance'))).toBe(false);
  expect(existsSync(join(coreDir, 'docs/conformance'))).toBe(false);
  expect(existsSync(join(coreDir, 'packages/{{NAME}}/docs'))).toBe(false);
  expectCleanRootConfigs(coreDir);
  expect(existsSync(join(coreDir, 'scripts/ci.ts'))).toBe(true);
  expect(existsSync(join(coreDir, 'docs/designs/tech-debt.md'))).toBe(false);
  const coreDesignsReadme = readFileSync(
    join(coreDir, 'docs/designs/README.md'),
    'utf8',
  );
  expect(coreDesignsReadme).not.toContain('tech-debt.md');
  expect(coreDesignsReadme).toContain('(待登记)');
  expect(coreDesignsReadme).not.toContain('\u2014');
  expect(
    existsSync(join(coreDir, 'scripts/lint-dependency-direction.ts')),
  ).toBe(false);
  expect(
    existsSync(join(coreDir, 'scripts/lint-dependency-direction.test.ts')),
  ).toBe(false);
  const coreScripts = (
    JSON.parse(readFileSync(join(coreDir, 'package.json'), 'utf8')) as {
      scripts: Record<string, string>;
    }
  ).scripts;
  expect(typeof coreScripts.ci).toBe('string');

  const prunedCi = readFileSync(join(coreDir, 'scripts/ci.ts'), 'utf8');
  expect(prunedCi).not.toMatch(/conformance/i);
  expect(prunedCi).not.toContain('lint:deps');
  expect(prunedCi).toContain(
    "import { spawn, spawnSync } from 'node:child_process';",
  );
  expect(prunedCi).toContain('interface Step {');
  expect(prunedCi).toContain(
    "import { makeTmpRoot } from './lib/tmp-root.ts';",
  );

  const help = runCi(coreDir, ['--help']);
  expect(help.status, formatSubprocDiag(help)).toBe(0);
  const printed = help.stdout;
  expect(printed).toContain('lint:backups');
  expect(printed).toContain('typecheck');
  expect(printed).not.toContain('--conformance');
  expect(printed).not.toContain('lint:deps');
  const coreConf = runCi(coreDir, ['--conformance']);
  expect(coreConf.status, formatSubprocDiag(coreConf)).toBe(2);
  expect(coreConf.stderr).toContain('--conformance');
  const corePlatform = runBunScript(coreDir, [
    'scripts/lint-cross-platform.ts',
  ]);
  expect(corePlatform.status, formatSubprocDiag(corePlatform)).toBe(0);
}

describe('真实模板端到端', () => {
  test(
    '两档 (standard / core) 裁剪后结构完整; core 档 bun scripts/ci.ts --help 仍可跑',
    () => {
      const root = makeTmpRoot('create-clis-tier-e2e-');
      createdRoots.push(root);

      const standardDir = buildTemplateCopy(root, 'standard');
      pruneTemplate(standardDir, removeRulesFor('standard'));
      assertStandardTier(standardDir);

      const coreDir = buildTemplateCopy(root, 'core');
      pruneTemplate(coreDir, removeRulesFor('core'));
      assertCoreTier(coreDir);
    },
    TIMEOUT_MS,
  );
});

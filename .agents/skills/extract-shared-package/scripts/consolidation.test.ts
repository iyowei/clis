/**
 * 收口前包拓扑整合检测与事务生命周期测试:
 * 1. 同域袖珍微库簇自动检出 cohesive-family-merge 并路由 consolidate-or-triage;
 * 2. 正交/重型子系统、外部依赖不同或公开包严格不触发误合并;
 * 3. 层级吸收 (parent-absorbs-leaf) 与混合副作用子路径聚合 (subpath-family-package) 精准识别;
 * 4. 事务模式 `--mode consolidate` 完整支持 begin-round / verify-round / commit-round / rollback-round 与 reject 抑制解封。
 */
import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { scanWorkspace } from './analyzer.ts';
import { loadLedger, resolveHomeTmpBase } from './ledger.ts';
import { buildExtractSummary } from './summary.ts';

const SKILL_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LOOP_CLI = join(SKILL_ROOT, 'scripts/extract-loop.ts');
const tmpRoots: string[] = [];

function makeRepo(files: Record<string, string>): string {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  const dir = join(home, 'tmp', `extract-cons-test-${id}`);
  fs.mkdirSync(dir, { recursive: true });
  tmpRoots.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    fs.mkdirSync(dirname(join(dir, rel)), { recursive: true });
    fs.writeFileSync(join(dir, rel), content, 'utf8');
  }
  return dir;
}

function runLoop(
  repo: string,
  args: string[],
  env?: Record<string, string>,
): { status: number | null; stdout: string; stderr: string } {
  const res = spawnSync('bun', [LOOP_CLI, ...args, '--repo', repo], {
    encoding: 'utf8',
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, ...env },
  });
  return { status: res.status, stdout: res.stdout, stderr: res.stderr };
}

const WS_PKG = '{"name":"ws","private":true,"workspaces":["packages/*"]}';
const cliPkg = (name: string, deps: Record<string, string>) =>
  JSON.stringify({
    name: `@demo/${name}`,
    bin: { [name]: 'bin/x.mjs' },
    devDependencies: deps,
  });
const sharedPkg = (
  name: string,
  opts?: { devDeps?: Record<string, string>; deps?: Record<string, string> },
) =>
  JSON.stringify({
    name: `@demo/${name}`,
    version: '1.0.0',
    private: true,
    clisRole: 'shared-lib',
    type: 'module',
    sideEffects: false,
    main: './dist/index.js',
    types: './dist/index.d.ts',
    exports: {
      '.': { types: './dist/index.d.ts', default: './dist/index.js' },
    },
    files: ['dist'],
    ...(opts?.deps ? { dependencies: opts.deps } : {}),
    ...(opts?.devDeps ? { devDependencies: opts.devDeps } : {}),
    scripts: { build: 'echo ok', typecheck: 'echo ok', test: 'echo ok' },
  });

const makeLines = (prefix: string, count: number): string =>
  `${Array.from({ length: count }, (_, i) => `export const ${prefix}_${i} = ${i};`).join('\n')}\n`;

function makeTwoTtyRepo(): string {
  const consumerSrc =
    "import { colWidth } from '@demo/tty-width';\nimport { sgr } from '@demo/tty-color';\nexport const run = (x: string) => sgr(String(colWidth(x)));\n";
  const consumerDeps = {
    '@demo/tty-width': '1.0.0',
    '@demo/tty-color': '1.0.0',
  };
  return makeRepo({
    'package.json': WS_PKG,
    'tsconfig.json': JSON.stringify({
      compilerOptions: {
        paths: {
          '@demo/tty-width': ['./packages/tty-width/src/index.ts'],
          '@demo/tty-color': ['./packages/tty-color/src/index.ts'],
        },
      },
    }),
    'docs/README.md':
      '# Docs\n- [@demo/tty-width](../packages/tty-width/README.md)\n- [@demo/tty-color](../packages/tty-color/README.md)\n',
    'packages/tty-width/package.json': sharedPkg('tty-width'),
    'packages/tty-width/README.md': '# width\n',
    'packages/tty-width/src/index.ts':
      'export function colWidth(s: string): number { return s.length; }\n',
    'packages/tty-color/package.json': sharedPkg('tty-color'),
    'packages/tty-color/README.md': '# color\n',
    'packages/tty-color/src/index.ts':
      'export function sgr(s: string): string { return s; }\n',
    'packages/alpha-cli/package.json': cliPkg('alpha-cli', consumerDeps),
    'packages/alpha-cli/src/cli.ts': consumerSrc,
    'packages/beta-cli/package.json': cliPkg('beta-cli', consumerDeps),
    'packages/beta-cli/src/cli.ts': consumerSrc,
  });
}

function writeMergedCliTty(repo: string, cleanupOld: boolean): void {
  fs.mkdirSync(join(repo, 'packages/cli-tty/src'), { recursive: true });
  fs.mkdirSync(join(repo, 'node_modules/@demo/cli-tty'), { recursive: true });
  fs.writeFileSync(
    join(repo, 'packages/cli-tty/package.json'),
    sharedPkg('cli-tty'),
  );
  fs.writeFileSync(
    join(repo, 'packages/cli-tty/tsconfig.build.json'),
    JSON.stringify({ compilerOptions: { paths: {}, noEmitOnError: true } }),
  );
  fs.writeFileSync(
    join(repo, 'packages/cli-tty/README.md'),
    '# @demo/cli-tty\nTerminal primitives.\n',
  );
  fs.writeFileSync(
    join(repo, 'packages/cli-tty/src/index.ts'),
    'export function colWidth(s: string): number { return s.length; }\nexport function sgr(s: string): string { return s; }\n',
  );
  fs.writeFileSync(
    join(repo, 'packages/cli-tty/src/index.test.ts'),
    'export {};\n',
  );
  if (!cleanupOld) return;
  fs.rmSync(join(repo, 'packages/tty-width'), { recursive: true, force: true });
  fs.rmSync(join(repo, 'packages/tty-color'), { recursive: true, force: true });
  fs.writeFileSync(
    join(repo, 'tsconfig.json'),
    JSON.stringify({
      compilerOptions: {
        paths: { '@demo/cli-tty': ['./packages/cli-tty/src/index.ts'] },
      },
    }),
  );
  fs.writeFileSync(
    join(repo, 'docs/README.md'),
    '# Docs\n- [@demo/cli-tty](../packages/cli-tty/README.md)\n',
  );
  for (const c of ['alpha-cli', 'beta-cli']) {
    fs.writeFileSync(
      join(repo, `packages/${c}/package.json`),
      cliPkg(c, { '@demo/cli-tty': '1.0.0' }),
    );
    fs.writeFileSync(
      join(repo, `packages/${c}/src/cli.ts`),
      "import { colWidth, sgr } from '@demo/cli-tty';\nexport const run = (x: string) => sgr(String(colWidth(x)));\n",
    );
  }
}

afterAll(() => {
  for (const dir of tmpRoots) {
    fs.rmSync(dir, { recursive: true, force: true });
    fs.rmSync(resolveHomeTmpBase(dir), { recursive: true, force: true });
  }
}, 30_000);

describe('收口前包拓扑整合检测 (collectConsolidationCandidates)', () => {
  test('检出同域袖珍微库簇 (tty-width / tty-color / tty-spinner) 并路由 consolidate-or-triage', () => {
    const deps = {
      '@demo/tty-width': '1.0.0',
      '@demo/tty-color': '1.0.0',
      '@demo/tty-spinner': '1.0.0',
    };
    const repo = makeRepo({
      'package.json': WS_PKG,
      'packages/tty-width/package.json': sharedPkg('tty-width'),
      'packages/tty-width/src/index.ts':
        'export function measureWidth(s: string): number { return s.length; }\n',
      'packages/tty-color/package.json': sharedPkg('tty-color'),
      'packages/tty-color/src/index.ts':
        'export function paintText(s: string): string { return s; }\n',
      'packages/tty-spinner/package.json': sharedPkg('tty-spinner', {
        devDeps: { '@demo/tty-width': '1.0.0', '@demo/tty-color': '1.0.0' },
      }),
      'packages/tty-spinner/src/index.ts':
        "import { measureWidth } from '@demo/tty-width';\nimport { paintText } from '@demo/tty-color';\nexport function frame(s: string): string { return paintText(s) + measureWidth(s); }\n",
      'packages/alpha-cli/package.json': cliPkg('alpha-cli', deps),
      'packages/alpha-cli/src/cli.ts': 'export const a = 1;\n',
      'packages/beta-cli/package.json': cliPkg('beta-cli', deps),
      'packages/beta-cli/src/cli.ts': 'export const b = 2;\n',
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    expect(report.consolidationCandidates.length).toBe(1);
    const cand = report.consolidationCandidates[0]!;
    expect(cand.pattern).toBe('cohesive-family-merge');
    expect(cand.members.map((m) => m.pkgName)).toEqual([
      '@demo/tty-color',
      '@demo/tty-spinner',
      '@demo/tty-width',
    ]);
    expect(cand.intraEdgeCount).toBe(2);
    expect(cand.redundantShellCount).toBe(2);
    expect(cand.sharedPrefix).toBe('tty');
    expect(report.nextAction.kind).toBe('consolidate-or-triage');
    expect(report.convergence.shouldStop).toBe(false);
  });

  test('反垃圾桶护栏: 体量已大、副作用层级不同或外部依赖不同的私库严禁误合并', () => {
    const allDeps = {
      '@demo/cli-tty': '1.0.0',
      '@demo/cli-i18n': '1.0.0',
      '@demo/cli-updater': '1.0.0',
      '@demo/fmt-core': '1.0.0',
      '@demo/fmt-yaml': '1.0.0',
    };
    const repo = makeRepo({
      'package.json': WS_PKG,
      'packages/cli-tty/package.json': sharedPkg('cli-tty'),
      'packages/cli-tty/src/index.ts': makeLines('tty', 480),
      'packages/cli-i18n/package.json': sharedPkg('cli-i18n', {
        devDeps: { '@demo/cli-tty': '1.0.0' },
      }),
      'packages/cli-i18n/src/index.ts':
        "import { readFileSync } from 'node:fs';\nexport function readLang(p: string): string { return readFileSync(p, 'utf8'); }\n",
      'packages/cli-updater/package.json': sharedPkg('cli-updater', {
        devDeps: { '@demo/cli-tty': '1.0.0', '@demo/cli-i18n': '1.0.0' },
      }),
      'packages/cli-updater/src/index.ts':
        "import { readFileSync } from 'node:fs';\nexport async function checkUpdate(u: string): Promise<string> { const r = await fetch(u); return r.status + readFileSync('x', 'utf8'); }\n",
      'packages/fmt-core/package.json': sharedPkg('fmt-core'),
      'packages/fmt-core/src/index.ts':
        'export function fmtCore(x: string): string { return x.trim(); }\n',
      'packages/fmt-yaml/package.json': sharedPkg('fmt-yaml', {
        deps: { yaml: '2.0.0' },
      }),
      'packages/fmt-yaml/src/index.ts':
        'export function fmtYaml(x: string): string { return x.trim(); }\n',
      'packages/one-cli/package.json': cliPkg('one-cli', allDeps),
      'packages/one-cli/src/cli.ts': 'export const o = 1;\n',
      'packages/two-cli/package.json': cliPkg('two-cli', allDeps),
      'packages/two-cli/src/cli.ts': 'export const t = 2;\n',
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    expect(report.consolidationCandidates).toEqual([]);
    expect(report.nextAction.kind).toBe('stop');
  });

  test('识别 parent-absorbs-leaf 与 subpath-family-package 两种组合形态', () => {
    const cliDeps = {
      '@demo/big-parent': '1.0.0',
      '@demo/net-pure': '1.0.0',
      '@demo/net-fs': '1.0.0',
    };
    const repo = makeRepo({
      'package.json': WS_PKG,
      'packages/micro-leaf/package.json': sharedPkg('micro-leaf'),
      'packages/micro-leaf/src/index.ts':
        'export function leafHelper(x: string): string { return x.toUpperCase(); }\n',
      'packages/big-parent/package.json': sharedPkg('big-parent', {
        devDeps: { '@demo/micro-leaf': '1.0.0' },
      }),
      'packages/big-parent/src/index.ts': `${makeLines('bp', 350)}import { leafHelper } from '@demo/micro-leaf';\nexport const runParent = (s: string) => leafHelper(s);\n`,
      'packages/net-pure/package.json': sharedPkg('net-pure'),
      'packages/net-pure/src/index.ts':
        'export function parseHost(h: string): string { return h.trim(); }\n',
      'packages/net-fs/package.json': sharedPkg('net-fs', {
        devDeps: { '@demo/net-pure': '1.0.0' },
      }),
      'packages/net-fs/src/index.ts':
        "import { readFileSync } from 'node:fs';\nimport { parseHost } from '@demo/net-pure';\nexport function loadHost(p: string): string { return parseHost(readFileSync(p, 'utf8')); }\n",
      'packages/a-cli/package.json': cliPkg('a-cli', cliDeps),
      'packages/a-cli/src/cli.ts': 'export const a = 1;\n',
      'packages/b-cli/package.json': cliPkg('b-cli', cliDeps),
      'packages/b-cli/src/cli.ts': 'export const b = 2;\n',
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    expect(report.consolidationCandidates.map((c) => c.pattern).sort()).toEqual(
      ['parent-absorbs-leaf', 'subpath-family-package'],
    );
  });
});

describe('consolidate 事务闭环、回滚恢复与 reject 抑制解封', () => {
  test('reject 抑制整合候选并在成员源码变化后自动解封; rollback 无损复原旧库', () => {
    const repo = makeTwoTtyRepo();
    const env = { EXTRACT_LEDGER_PATH: join(repo, '.tmp-cons-rej.json') };
    const scan1 = JSON.parse(runLoop(repo, ['scan'], env).stdout) as {
      nextAction: { kind: string; targetFingerprint: string };
    };
    expect(scan1.nextAction.kind).toBe('consolidate-or-triage');
    const fp = scan1.nextAction.targetFingerprint;

    expect(
      runLoop(
        repo,
        [
          'reject',
          '--fingerprint',
          fp,
          '--status',
          'rejected',
          '--reason',
          '先验证抑制',
        ],
        env,
      ).status,
    ).toBe(0);
    expect(
      (
        JSON.parse(runLoop(repo, ['scan'], env).stdout) as {
          nextAction: { kind: string };
        }
      ).nextAction.kind,
    ).toBe('stop');

    fs.appendFileSync(
      join(repo, 'packages/tty-width/src/index.ts'),
      'export const extraWidth = 2;\n',
    );
    expect(
      (
        JSON.parse(runLoop(repo, ['scan'], env).stdout) as {
          nextAction: { kind: string };
        }
      ).nextAction.kind,
    ).toBe('consolidate-or-triage');

    const begin = runLoop(
      repo,
      [
        'begin-round',
        '--mode',
        'consolidate',
        '--name',
        '@demo/cli-tty',
        '--dir',
        'packages/cli-tty',
        '--sources',
        'packages/tty-width,packages/tty-color',
      ],
      env,
    );
    expect(begin.status).toBe(0);
    const cp = JSON.parse(begin.stdout) as { roundId: string };
    writeMergedCliTty(repo, true);
    expect(
      runLoop(repo, ['rollback-round', '--round', cp.roundId], env).status,
    ).toBe(0);
    expect(fs.existsSync(join(repo, 'packages/tty-width/src/index.ts'))).toBe(
      true,
    );
    expect(fs.existsSync(join(repo, 'packages/cli-tty'))).toBe(false);
  }, 30_000);

  test('verify-round --mode consolidate 拦截未清理旧包, 清理后通过并由 commit-round 记入 summary', () => {
    const repo = makeTwoTtyRepo();
    const env = { EXTRACT_LEDGER_PATH: join(repo, '.tmp-cons-ok.json') };
    const fp = (
      JSON.parse(runLoop(repo, ['scan'], env).stdout) as {
        nextAction: { targetFingerprint: string };
      }
    ).nextAction.targetFingerprint;

    const begin = runLoop(
      repo,
      [
        'begin-round',
        '--mode',
        'consolidate',
        '--name',
        '@demo/cli-tty',
        '--dir',
        'packages/cli-tty',
        '--sources',
        'packages/tty-width,packages/tty-color',
        '--touch',
        'packages/alpha-cli/package.json,packages/alpha-cli/src/cli.ts,packages/beta-cli/package.json,packages/beta-cli/src/cli.ts',
      ],
      env,
    );
    expect(begin.status).toBe(0);
    const cp = JSON.parse(begin.stdout) as { roundId: string };

    writeMergedCliTty(repo, false);
    expect(
      runLoop(
        repo,
        [
          'verify-round',
          '--mode',
          'consolidate',
          '--dir',
          'packages/cli-tty',
          '--round',
          cp.roundId,
          '--skip-ci',
        ],
        env,
      ).status,
    ).toBe(1);

    writeMergedCliTty(repo, true);
    expect(
      runLoop(
        repo,
        [
          'verify-round',
          '--mode',
          'consolidate',
          '--dir',
          'packages/cli-tty',
          '--round',
          cp.roundId,
          '--skip-ci',
        ],
        env,
      ).status,
    ).toBe(0);
    expect(
      runLoop(
        repo,
        [
          'commit-round',
          '--fingerprint',
          fp,
          '--name',
          '@demo/cli-tty',
          '--reason',
          '合并 tty-width 与 tty-color 为内聚终端库',
          '--mode',
          'consolidate',
          '--round',
          cp.roundId,
        ],
        env,
      ).status,
    ).toBe(0);

    process.env.EXTRACT_LEDGER_PATH = env.EXTRACT_LEDGER_PATH;
    try {
      const ldg = loadLedger(repo);
      const sum = buildExtractSummary(scanWorkspace(repo, ldg), ldg);
      expect(sum.consolidatedPackages.length).toBe(1);
      expect(sum.consolidatedPackages[0]?.packageName).toBe('@demo/cli-tty');
      expect(sum.pendingConsolidations).toEqual([]);
      expect(sum.nextAction.kind).toBe('stop');
    } finally {
      delete process.env.EXTRACT_LEDGER_PATH;
    }
  }, 30_000);
});

import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { scanWorkspace } from './analyzer.ts';
import { resolveRepoRoot } from './cli-helpers.ts';
import { detectMutClosureCapture } from './closure-capture.ts';
import { hasMarkdownLinkToPkgReadme } from './doc-link-lint.ts';
import { deriveDomainLeakTerms } from './domain-terms.ts';
import { evaluateEssenceProposal } from './essence-gate.ts';
import { detectSideEffects } from './fingerprint.ts';
import { expandWorkspaceDirs, walkFilesUnder } from './fs-utils.ts';
import { extractImports } from './import-parser.ts';
import { tokenizeSource } from './lexer.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

const tmpRoots: string[] = [];
const SKILL_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LOOP_CLI = join(SKILL_ROOT, 'scripts/extract-loop.ts');
const CLI_VERIFY_MOD = join(SKILL_ROOT, 'scripts/cli-verify.ts');

function makeIsolatedHome(): {
  home: string;
  env: Record<string, string>;
} {
  const home = mkdtempSync(join(tmpdir(), 'extract-hl-home-'));
  tmpRoots.push(home);
  return {
    home,
    env: {
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(home, 'AppData', 'Local'),
      XDG_CONFIG_HOME: join(home, '.config'),
    },
  };
}

function makeSandboxRepo(files: Record<string, unknown>): string {
  const dir = mkdtempSync(join(tmpdir(), 'extract-hl-repo-'));
  tmpRoots.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(dir, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(
      abs,
      typeof content === 'string' ? content : JSON.stringify(content, null, 2),
      'utf8',
    );
  }
  return dir;
}

function runCli(
  args: readonly string[],
  opts: { cwd?: string; env?: Record<string, string> } = {},
) {
  const res = spawnSync('bun', [LOOP_CLI, ...args], {
    cwd: opts.cwd,
    encoding: 'utf8',
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, ...opts.env },
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
    error: res.error?.message,
  };
}

afterAll(() => {
  for (const dir of tmpRoots) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 30_000);

describe('Harden-Loop Slice 1 回归测试 [HL-R1]', () => {
  test('[HL-R1-1] runWorkspaceCiVerify 遇损坏或非对象根 package.json 必须非零失败而非静默放行', () => {
    const { env } = makeIsolatedHome();
    const corruptRepo = makeSandboxRepo({
      'package.json': '{ broken json',
    });
    const nullRepo = makeSandboxRepo({
      'package.json': 'null',
    });
    const runner = join(corruptRepo, '_run-ci-verify.ts');
    writeFileSync(
      runner,
      `import { runWorkspaceCiVerify } from ${JSON.stringify(CLI_VERIFY_MOD)};\nrunWorkspaceCiVerify(process.argv[2]!, 'verify-round');\n`,
      'utf8',
    );

    const resCorrupt = spawnSync('bun', [runner, corruptRepo], {
      encoding: 'utf8',
      timeout: 30_000,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, ...env },
    });
    expect(
      resCorrupt.status,
      `${resCorrupt.error?.message ?? ''} ${resCorrupt.stderr}`,
    ).toBe(1);
    expect(resCorrupt.stderr).toContain('根 package.json 解析失败');

    const resNull = spawnSync('bun', [runner, nullRepo], {
      encoding: 'utf8',
      timeout: 30_000,
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, ...env },
    });
    expect(
      resNull.status,
      `${resNull.error?.message ?? ''} ${resNull.stderr}`,
    ).toBe(1);
    expect(resNull.stderr).toContain('根 package.json 解析失败');
  }, 30_000);

  test('[HL-R1-2] 拒绝纯空白 --repo 回退扫主仓, 并拦截重复单值旗标防止 --touch 静默丢失备份', () => {
    const { env } = makeIsolatedHome();
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-flags',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': { name: '@hl/a' },
      'packages/b/package.json': { name: '@hl/b' },
    });

    // resolveRepoRoot 显式传入空白 --repo 必须抛错, 严禁静默回退 cwd
    expect(() => resolveRepoRoot(['--repo', ''])).toThrow(/--repo/);
    expect(() => resolveRepoRoot(['--repo', '   '])).toThrow(/--repo/);

    // CLI 层传入纯空白 --repo 必须以退出码 2 拒绝
    const blankRepoRes = runCli(['round-status', '--repo', '   '], {
      cwd: repo,
      env,
    });
    expect(
      blankRepoRes.status,
      `${blankRepoRes.error ?? ''} ${blankRepoRes.stderr}`,
    ).toBe(2);
    expect(blankRepoRes.stderr).toContain('--repo');

    // 重复传 --touch 必须以退出码 2 拒绝, 防止第二份备份路径静默丢失
    const dupTouchRes = runCli(
      [
        'begin-round',
        '--name',
        '@hl/lib',
        '--dir',
        'packages/lib',
        '--touch',
        'packages/a/package.json',
        '--touch',
        'packages/b/package.json',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(
      dupTouchRes.status,
      `${dupTouchRes.error ?? ''} ${dupTouchRes.stderr}`,
    ).toBe(2);
    expect(dupTouchRes.stderr).toContain('重复传入');

    // --signatures 允许重复传入 (符合 collectSignatureArgs 契约)
    const multiSigRes = runCli(
      [
        'check-proposal',
        '--name',
        '@hl/text-pad',
        '--description',
        'Pad unicode text width deterministically',
        '--consumers',
        '@hl/a,@hl/b',
        '--exports',
        'padLeft,padRight',
        '--signatures',
        'padLeft(s: string, w: number): string',
        '--signatures',
        'padRight(s: string, w: number): string',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(
      multiSigRes.status,
      `${multiSigRes.error ?? ''} ${multiSigRes.stderr}`,
    ).toBe(0);
  }, 30_000);

  test('[HL-R1-3] 工作区存在依赖方向/环违规时 convergence.shouldStop 必须与 fix-graph-violations 保持一致', () => {
    const cloneFn = `
      export function clampValue(val: number, min: number, max: number): number {
        if (Number.isNaN(val)) return min;
        if (val < min) return min;
        if (val > max) return max;
        return Math.round(val * 100) / 100;
      }
    `;
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-viol',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': {
        name: '@hl/a',
        bin: { a: 'bin/a.mjs' },
        dependencies: { '@hl/b': '1.0.0' },
      },
      'packages/a/src/math.ts': cloneFn,
      'packages/b/package.json': {
        name: '@hl/b',
        bin: { b: 'bin/b.mjs' },
        dependencies: { '@hl/a': '1.0.0' },
      },
      'packages/b/src/math.ts': cloneFn,
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    expect(report.nextAction.kind).toBe('fix-graph-violations');
    expect(report.convergence.shouldStop).toBe(true);
    expect(report.convergence.reason).toContain('依赖方向或环违规');
  });

  test('[HL-R1-4] closure-capture 准确识别前缀 ++/-- 与数组变异方法, 且不被内层同名 let 遮蔽误报', () => {
    expect(
      detectMutClosureCapture(
        tokenizeSource(
          'export function f(xs: number[]) { let n = 0; xs.forEach(() => { ++n; }); return n; }',
        ),
      ),
    ).toBe(true);
    expect(
      detectMutClosureCapture(
        tokenizeSource(
          'export function f(xs: number[]) { let n = 5; xs.forEach(() => { --n; }); return n; }',
        ),
      ),
    ).toBe(true);
    expect(
      detectMutClosureCapture(
        tokenizeSource(
          'export function f(xs: number[]) { let out: number[] = []; xs.forEach((x) => { out.push(x); }); return out; }',
        ),
      ),
    ).toBe(true);
    expect(
      detectMutClosureCapture(
        tokenizeSource(
          'export function f() { let x = 0; const g = () => { let x = 1; x += 2; return x; }; return g() + x; }',
        ),
      ),
    ).toBe(false);
  });
});

describe('Harden-Loop Slice 2 回归测试 [HL-R2]', () => {
  test('[HL-R2-1] 损坏或非对象 .extract-shared-package.json 必须抛错防领域词防线静默失效; 覆盖自定义领域词、简写仓库与本质预审泄漏/告警', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-r2',
        private: true,
        repository: 'acme/hl-r2-repo',
        workspaces: ['packages/*'],
      },
      '.extract-shared-package.json': {
        domainTerms: ['SecretWidget', '  ', 'ab'],
      },
      'packages/alpha/package.json': {
        name: '@hl/alpha',
        bin: { a: 'bin/a.mjs' },
      },
      'packages/beta/package.json': {
        name: '@hl/beta',
        bin: { b: 'bin/b.mjs' },
      },
    });
    const graph = buildWorkspaceGraph(repo);
    const terms = deriveDomainLeakTerms(graph);
    expect(terms).toContain('secretwidget');
    expect(terms).not.toContain('ab');

    expect(
      hasMarkdownLinkToPkgReadme(
        '[u](https://github.com/acme/hl-r2-repo/blob/main/packages/u/README.md)',
        'docs/README.md',
        'packages/u',
        repo,
      ),
    ).toBe(true);

    const leaked = evaluateEssenceProposal(graph, {
      packageName: '@hl/alpha-pad',
      description: 'Pad strings and format output cleanly',
      consumers: ['@hl/alpha', '@hl/beta'],
      exportedSymbols: ['parseBetaValue'],
    });
    expect(leaked.passed).toBe(false);
    expect(leaked.violations.some((v) => v.includes('包名泄漏'))).toBe(true);
    expect(leaked.violations.some((v) => v.includes('parseBetaValue'))).toBe(
      true,
    );
    expect(leaked.warnings.length).toBeGreaterThan(0);

    writeFileSync(
      join(repo, '.extract-shared-package.json'),
      '{ "domainTerms": ["SecretWidget",] }',
      'utf8',
    );
    expect(() => deriveDomainLeakTerms(graph)).toThrow(
      /\.extract-shared-package\.json 解析失败/,
    );

    writeFileSync(join(repo, '.extract-shared-package.json'), 'null', 'utf8');
    expect(() => deriveDomainLeakTerms(graph)).toThrow(/根节点不是 JSON 对象/);
  });

  test('[HL-R2-2] capability-cluster 仅共享 Node 内置模块导入、无代码克隆时不得劫持为 migration-residue / cleanup-residue', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'hl-cap-echo',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/exec-lib/package.json': {
        name: '@hl/exec-lib',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/app-a/package.json': {
        name: '@hl/app-a',
        bin: { a: 'bin/a.mjs' },
        devDependencies: { '@hl/exec-lib': '1.0.0' },
      },
      'packages/app-b/package.json': {
        name: '@hl/app-b',
        bin: { b: 'bin/b.mjs' },
        devDependencies: { '@hl/exec-lib': '1.0.0' },
      },
      'packages/exec-lib/src/index.ts': [
        "import { createHash } from 'node:crypto';",
        "import { readFileSync } from 'node:fs';",
        'export function sha256File(p: string): string {',
        '  const buf = readFileSync(p);',
        "  const h = createHash('sha256');",
        '  h.update(buf);',
        "  const hex = h.digest('hex');",
        "  if (hex.length === 0) return '0';",
        '  if (hex.length > 64) return hex.slice(0, 64);',
        "  if (hex.startsWith('00')) return hex.toUpperCase();",
        "  if (hex.endsWith('ff')) return hex.toLowerCase();",
        '  return hex.trim();',
        '}',
        "export const ALGO = 'sha256';",
        'export const VERSION = 1;',
        "export const EMPTY_HASH = 'e3b0c442';",
      ].join('\n'),
      'packages/app-a/src/token.ts': [
        "import { randomBytes } from 'node:crypto';",
        "import { writeFileSync } from 'node:fs';",
        'export function writeSessionToken(dest: string, bytes: number): number {',
        '  let size = bytes;',
        '  if (size < 8) size = 8;',
        '  if (size > 128) size = 128;',
        '  const raw = randomBytes(size);',
        "  const encoded = raw.toString('base64url');",
        '  const payload = JSON.stringify({ token: encoded, issued: Date.now() });',
        "  writeFileSync(dest, payload, 'utf8');",
        '  let checksum = 0;',
        '  for (let i = 0; i < encoded.length; i += 1) {',
        '    checksum += encoded.charCodeAt(i);',
        '  }',
        '  return checksum;',
        '}',
      ].join('\n'),
      'packages/app-b/src/index.ts': 'export const b = 1;\n',
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 1,
      records: [
        {
          fingerprint: 'fp-prev',
          status: 'accepted',
          packageName: '@hl/exec-lib',
          reason: 'extracted',
          memberDigests: {},
          distinctDomains: 2,
          recordedAt: new Date().toISOString(),
        },
      ],
    });
    expect(report.migrationResidues).toHaveLength(0);
    expect(report.nextAction.kind).not.toBe('cleanup-residue');
    expect(report.clusters.some((c) => c.kind === 'capability-cluster')).toBe(
      true,
    );
  });
});

describe('Harden-Loop Slice 3 回归测试 [HL-R3]', () => {
  test('[HL-R3-1] 未闭合块注释不泄漏尾字符、import type 默认值导入不误判为纯类型、walkFilesUnder 遇普通文件不抛 ENOTDIR', () => {
    expect(
      tokenizeSource('const a = 1; /* unterminated x').map((t) => t.value),
    ).toEqual(['const', 'a', '=', '1', ';']);
    expect(tokenizeSource('/* z')).toEqual([]);

    const impVal = extractImports(
      tokenizeSource("import type from './val.ts';\nimport './side.ts';"),
    );
    expect(impVal).toEqual([
      { specifier: './val.ts', isTypeOnly: false },
      { specifier: './side.ts', isTypeOnly: false },
    ]);

    expect(
      detectSideEffects(
        'Bun.spawnSync(["echo"]); process.stdout.write("x");',
        [],
      ),
    ).toEqual(['process', 'tty']);

    const repo = makeSandboxRepo({
      'README.md': '# doc\n',
      'packages/nested/sub/package.json': { name: '@hl/sub' },
    });
    expect(walkFilesUnder(repo, 'README.md', () => true)).toEqual([]);
    expect(expandWorkspaceDirs(repo, ['packages/**'])).toEqual([
      'packages/nested/sub',
    ]);
  });
});

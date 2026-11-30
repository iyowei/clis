import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { scanWorkspace } from './analyzer.ts';
import { resolveRepoRoot } from './cli-helpers.ts';
import { detectMutClosureCapture } from './closure-capture.ts';
import { tokenizeSource } from './lexer.ts';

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
});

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

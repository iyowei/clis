import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const tmpRoots: string[] = [];
const SKILL_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LOOP_CLI = join(SKILL_ROOT, 'scripts/extract-loop.ts');

function createIsolatedEnv(baseDir: string): Record<string, string> {
  const isoHome = join(baseDir, 'isolated-home');
  mkdirSync(isoHome, { recursive: true });
  return {
    HOME: isoHome,
    USERPROFILE: isoHome,
    APPDATA: join(isoHome, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(isoHome, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(isoHome, '.config'),
    EXTRACT_LEDGER_PATH: join(isoHome, 'ledger.json'),
  };
}

function makeIsolatedSandbox(files: Record<string, unknown>): {
  repo: string;
  env: Record<string, string>;
} {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const base = join(
    home,
    'tmp',
    `extract-harden-e2e-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  const repo = join(base, 'repo');
  mkdirSync(repo, { recursive: true });
  tmpRoots.push(base);
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(repo, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(
      abs,
      typeof content === 'string' ? content : JSON.stringify(content, null, 2),
      'utf8',
    );
  }
  return { repo, env: createIsolatedEnv(base) };
}

function runCli(args: readonly string[], env: Record<string, string>) {
  const res = spawnSync('bun', [LOOP_CLI, ...args], {
    encoding: 'utf8',
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, ...env },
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

describe('Slice 6 端到端黑盒闭环、residue 台账隔离与错误格式化 [R6-1]', () => {
  test('[R6-1] residue 提交写 status=cleaned 不污染 extractedPackages; 省 --round 时 verify-round 自动校验活跃检查点; 禁 --into 混用与裸栈报错', () => {
    const sharedCode = [
      'export function normalizeSlug(raw: string, maxLen: number): string {',
      '  const trimmed = raw.trim().toLowerCase();',
      '  const clean = trimmed.replace(/[^a-z0-9]+/g, "-");',
      '  if (clean.length === 0) return "item";',
      '  const bounded = clean.slice(0, Math.max(1, maxLen));',
      '  return bounded.replace(/^-|-$/g, "");',
      '}',
      '',
    ].join('\n');

    const { repo, env } = makeIsolatedSandbox({
      'package.json': {
        name: 'e2e-residue',
        private: true,
        workspaces: ['packages/*'],
        scripts: { test: 'bun -e "process.exit(0)"' },
      },
      'packages/slug-lib/package.json': {
        name: '@e2e/slug-lib',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/slug-lib/src/index.ts': sharedCode,
      'packages/cli-a/package.json': {
        name: '@e2e/cli-a',
        bin: { a: 'bin/a.mjs' },
        devDependencies: { '@e2e/slug-lib': '1.0.0' },
      },
      'packages/cli-a/src/local.ts': sharedCode,
      'packages/cli-b/package.json': {
        name: '@e2e/cli-b',
        bin: { b: 'bin/b.mjs' },
        devDependencies: { '@e2e/slug-lib': '1.0.0' },
      },
      'packages/cli-b/src/index.ts':
        'import { normalizeSlug } from "@e2e/slug-lib"; export const s = normalizeSlug("a", 4);\n',
    });

    // 1) 非 reabsorb 模式传入 --into 必须立即参数报错退 2 (不占活跃锁)
    const badInto = runCli(
      [
        'begin-round',
        '--mode',
        'extract',
        '--name',
        '@e2e/new-lib',
        '--dir',
        'packages/new-lib',
        '--into',
        'packages/cli-a/src/new-lib',
        '--repo',
        repo,
      ],
      env,
    );
    expect(badInto.status).toBe(2);
    expect(badInto.stderr).toContain('--into');

    // 2) 域错误 (如 extract 指向已存在目录) 必须输出简洁中文 stderr (不倾倒 JS 堆栈片段)
    const existingErr = runCli(
      [
        'begin-round',
        '--mode',
        'extract',
        '--name',
        '@e2e/cli-a',
        '--dir',
        'packages/cli-a',
        '--repo',
        repo,
      ],
      env,
    );
    expect(existingErr.status).toBe(1);
    expect(existingErr.stderr).toContain('已存在');
    expect(existingErr.stderr).not.toContain('at beginRoundCheckpoint');

    // 3) 完整 residue 黑盒闭环: scan -> begin-round -> verify-round (省略 --round!) -> commit-round -> summary
    const scan1 = runCli(['scan', '--repo', repo], env);
    expect(scan1.status, scan1.stderr).toBe(0);
    const parsedScan1 = JSON.parse(scan1.stdout) as {
      nextAction: { kind: string; targetFingerprint: string };
    };
    expect(parsedScan1.nextAction.kind).toBe('cleanup-residue');
    const residueFp = parsedScan1.nextAction.targetFingerprint;

    const beginRes = runCli(
      [
        'begin-round',
        '--mode',
        'residue',
        '--name',
        `residue-${residueFp}`,
        '--dir',
        'packages/cli-a',
        '--touch',
        'packages/cli-a/src/local.ts',
        '--repo',
        repo,
      ],
      env,
    );
    expect(beginRes.status, beginRes.stderr).toBe(0);
    const cp = JSON.parse(beginRes.stdout) as { roundId: string };

    // 省略 --round 与 --mode 时, verify-round 必须自动从活跃检查点识别 residue 模式并校验通过
    const verifyAuto = runCli(
      ['verify-round', '--dir', 'packages/cli-a', '--skip-ci', '--repo', repo],
      env,
    );
    expect(verifyAuto.status, verifyAuto.stderr).toBe(0);
    expect(JSON.parse(verifyAuto.stdout)).toMatchObject({
      ok: true,
      phase: 'residue-lint-only',
    });

    // 删除消费方残余代码并提交 residue 轮次
    writeFileSync(
      join(repo, 'packages/cli-a/src/local.ts'),
      'import { normalizeSlug } from "@e2e/slug-lib"; export const localSlug = normalizeSlug("x", 8);\n',
    );
    const commitRes = runCli(
      [
        'commit-round',
        '--mode',
        'residue',
        '--fingerprint',
        residueFp,
        '--name',
        '@e2e/slug-lib',
        '--reason',
        '清理迁移残余并切换导入',
        '--round',
        cp.roundId,
        '--repo',
        repo,
      ],
      env,
    );
    expect(commitRes.status, commitRes.stderr).toBe(0);
    expect(JSON.parse(commitRes.stdout)).toMatchObject({
      ok: true,
      status: 'cleaned',
      roundsExecuted: 1,
    });

    // summary.extractedPackages 不得被既有共享库的 residue 清理污染
    const sumRes = runCli(['summary', '--repo', repo], env);
    expect(sumRes.status, sumRes.stderr).toBe(0);
    const summary = JSON.parse(sumRes.stdout) as {
      activeRoundId: string | null;
      extractedPackages: unknown[];
      nextAction: { kind: string };
    };
    expect(summary.activeRoundId).toBeNull();
    expect(summary.extractedPackages).toEqual([]);
    expect(summary.nextAction.kind).toBe('stop');
  });
});

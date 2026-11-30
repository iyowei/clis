/**
 * 门禁链自动探测、子进程执行、先红后绿双跑物理验真与限定范围本地原子提交助手。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { copyFilesSubset, withTempIsolatedHome } from './fs-guard.ts';
import type {
  GateStepResult,
  RedBeforeGreenProof,
  RoundState,
  TargetMetadata,
} from './types.ts';

export interface GateCommand {
  name: string;
  bin: string;
  args: string[];
  cwd?: string;
  useIsolatedHome?: boolean;
}

function clipOutput(stdout: string, stderr: string, max = 900): string {
  const combined = `${stdout}\n${stderr}`.trim();
  if (combined.length <= max) return combined;
  return `${combined.slice(0, max)}...[truncated]`;
}

/** 自动为目标目录推导确定性门禁链 (兼容 skill / workspace package / 通用 TS 目录) */
export function detectTargetGates(
  repoRoot: string,
  meta: TargetMetadata,
  touchedDocs: boolean,
): GateCommand[] {
  const gates: GateCommand[] = [];
  const rootPkgPath = join(repoRoot, 'package.json');
  const targetPkgPath = join(repoRoot, meta.targetRel, 'package.json');

  if (existsSync(rootPkgPath)) {
    try {
      const rootPkg = JSON.parse(readFileSync(rootPkgPath, 'utf8')) as {
        scripts?: Record<string, unknown>;
      };
      if (typeof rootPkg.scripts?.['format-check'] === 'string') {
        gates.push({
          name: 'fmt',
          bin: 'bun',
          args: ['fmt', '--check', meta.targetRel],
        });
      }
    } catch {
      // 忽略异常根清单
    }
  }

  if (existsSync(join(repoRoot, '.oxlintrc.json'))) {
    gates.push({
      name: 'oxlint',
      bin: 'bun',
      args: ['x', 'oxlint', meta.targetRel],
    });
  }

  let addedTypecheck = false;
  if (existsSync(targetPkgPath)) {
    try {
      const targetPkg = JSON.parse(readFileSync(targetPkgPath, 'utf8')) as {
        scripts?: Record<string, unknown>;
      };
      if (typeof targetPkg.scripts?.typecheck === 'string') {
        gates.push({
          name: 'typecheck',
          bin: 'bun',
          args: ['run', 'typecheck'],
          cwd: join(repoRoot, meta.targetRel),
        });
        addedTypecheck = true;
      }
    } catch {
      // 忽略异常包清单
    }
  }
  if (!addedTypecheck && existsSync(join(repoRoot, 'tsconfig.json'))) {
    gates.push({
      name: 'typecheck',
      bin: 'bun',
      args: ['check', meta.targetRel],
    });
  }

  if (meta.totalTestFiles > 0) {
    gates.push({
      name: 'test',
      bin: 'bun',
      args: ['test', `./${meta.targetRel}`],
      useIsolatedHome: true,
    });
  }

  if (
    existsSync(join(repoRoot, 'scripts/lint-doc-references.ts')) &&
    (meta.kind === 'skill' || touchedDocs)
  ) {
    gates.push({
      name: 'doc-refs',
      bin: 'bun',
      args: ['scripts/lint-doc-references.ts'],
    });
  }

  return gates;
}

export function executeGate(
  repoRoot: string,
  gate: GateCommand,
): GateStepResult {
  const t0 = Date.now();
  const runWithEnv = (env: Record<string, string>) =>
    spawnSync(gate.bin, gate.args, {
      cwd: gate.cwd ?? repoRoot,
      encoding: 'utf8',
      env,
      timeout: 120_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    });

  const res = gate.useIsolatedHome
    ? withTempIsolatedHome('harden-gate-', (_h, env) => runWithEnv(env))
    : runWithEnv(process.env as Record<string, string>);

  return {
    name: gate.name,
    command: `${gate.bin} ${gate.args.join(' ')}`,
    passed: res.status === 0,
    exitCode: res.status,
    durationMs: Date.now() - t0,
    outputExcerpt: clipOutput(
      res.stdout ?? '',
      res.stderr ?? res.error?.message ?? '',
    ),
  };
}

/** 先红后绿物理验真: 临时还原被改生产文件快照, 实跑新增/变更测试确认必红, finally 绝对恢复候选代码 */
export function verifyRedBeforeGreen(
  repoRoot: string,
  round: RoundState,
  prodChanged: readonly string[],
  testChanged: readonly string[],
): RedBeforeGreenProof {
  const candidateBackupDir = mkdtempSync(join(tmpdir(), 'harden-rbg-'));
  copyFilesSubset(repoRoot, candidateBackupDir, prodChanged);

  let redExitCode: number | null = null;
  let redOutput = '';
  try {
    copyFilesSubset(round.snapshotDir, repoRoot, prodChanged);
    withTempIsolatedHome('harden-rbg-test-', (_h, env) => {
      const testArgs = ['test', ...testChanged.map((f) => `./${f}`)];
      const res = spawnSync('bun', testArgs, {
        cwd: repoRoot,
        encoding: 'utf8',
        env,
        timeout: 60_000,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      redExitCode = res.status;
      redOutput = clipOutput(
        res.stdout ?? '',
        res.stderr ?? res.error?.message ?? '',
        500,
      );
    });
  } finally {
    copyFilesSubset(candidateBackupDir, repoRoot, prodChanged);
    rmSync(candidateBackupDir, { recursive: true, force: true });
  }

  return {
    mode: 'verified',
    testedFiles: [...testChanged],
    redConfirmed: redExitCode !== null && redExitCode !== 0,
    redExitCode,
    redOutputExcerpt: redOutput,
  };
}

/** 仅暂存并提交本轮目标目录内经验证的变更文件 (严禁 git push, 严禁夹带 AGENTS.md 等外部文件) */
export function createScopedLocalCommit(
  repoRoot: string,
  touchedFiles: readonly string[],
  message: string,
): string | null {
  if (!existsSync(join(repoRoot, '.git')) || touchedFiles.length === 0) {
    return null;
  }
  const addRes = spawnSync('git', ['add', '--', ...touchedFiles], {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout: 15_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (addRes.status !== 0) {
    throw new Error(
      `git add 失败: ${(addRes.stderr ?? addRes.error?.message ?? '').trim()}`,
    );
  }
  const commitRes = spawnSync(
    'git',
    ['commit', '--only', '-m', message, '--', ...touchedFiles],
    {
      cwd: repoRoot,
      encoding: 'utf8',
      timeout: 30_000,
      stdio: ['ignore', 'pipe', 'pipe'],
    },
  );
  if (commitRes.status !== 0) {
    throw new Error(
      `git commit 失败: ${(commitRes.stderr ?? commitRes.stdout ?? '').trim()}`,
    );
  }
  const hashRes = spawnSync('git', ['rev-parse', '--short', 'HEAD'], {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout: 10_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  return hashRes.status === 0 ? hashRes.stdout.trim() : null;
}

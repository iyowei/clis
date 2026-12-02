/**
 * 轮次验证子命令执行器 (`verify-round` / `verify-reabsorb`) 与通用仓库 CI 验证调度器。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import {
  assertInsideRepo,
  assertReabsorbCheckpointMatch,
  assertRoundCheckpointMatch,
  formatCliUsage as formatUsage,
  getFlag,
  hasFlag,
  splitCsv,
  writeOut,
} from './cli-helpers.ts';
import { checkpointFilePath, loadCheckpoint, loadLedger } from './ledger.ts';
import { lintExtractedPackage } from './package-lint.ts';
import { lintReabsorbedTarget, verifyStaticCleanup } from './reabsorb-lint.ts';
import type { RoundMode } from './types.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

function runStepOrExit(
  repoRoot: string,
  phaseLabel: string,
  args: readonly string[],
): void {
  const ci = spawnSync('bun', args, {
    cwd: repoRoot,
    timeout: 300_000,
    stdio: ['ignore', 'inherit', 'inherit'],
  });
  if (ci.status !== 0) {
    const errDetail = ci.error?.message ? ` (${ci.error.message})` : '';
    process.stderr.write(
      `\n${phaseLabel}: bun ${args.join(' ')} 退出码 ${ci.status ?? 1}${errDetail}\n`,
    );
    process.exit(ci.status ?? 1);
  }
}

export function runWorkspaceCiVerify(
  repoRoot: string,
  phaseLabel: string,
): void {
  if (existsSync(join(repoRoot, 'scripts/ci.ts'))) {
    runStepOrExit(repoRoot, phaseLabel, ['scripts/ci.ts', '--verify']);
    return;
  }
  const rootPkgPath = join(repoRoot, 'package.json');
  if (!existsSync(rootPkgPath)) return;
  let scripts: Record<string, unknown> = {};
  try {
    const raw = JSON.parse(readFileSync(rootPkgPath, 'utf8')) as unknown;
    if (raw === null || typeof raw !== 'object' || Array.isArray(raw)) {
      throw new Error('根节点不是 JSON 对象');
    }
    const rawScripts = (raw as { scripts?: unknown }).scripts;
    if (
      rawScripts !== null &&
      typeof rawScripts === 'object' &&
      !Array.isArray(rawScripts)
    ) {
      scripts = rawScripts as Record<string, unknown>;
    }
  } catch (err) {
    process.stderr.write(
      `${phaseLabel}: 根 package.json 解析失败 (${err instanceof Error ? err.message : String(err)}), 无法执行自动 CI 验证\n`,
    );
    process.exit(1);
  }
  if (typeof scripts.ci === 'string') {
    runStepOrExit(repoRoot, phaseLabel, ['run', 'ci']);
    return;
  }
  const fallbackOrder = ['typecheck', 'build', 'test'].filter(
    (name) => typeof scripts[name] === 'string',
  );
  if (fallbackOrder.length === 0) {
    process.stderr.write(
      `${phaseLabel}: 未发现 scripts/ci.ts 或根 package.json ci/typecheck/build/test 脚本, 跳过自动 CI\n`,
    );
    return;
  }
  for (const scriptName of fallbackOrder) {
    runStepOrExit(repoRoot, phaseLabel, ['run', scriptName]);
  }
}

function resolveActiveVerifyRoundId(
  repoRoot: string,
  explicitRoundId?: string,
): string | undefined {
  if (explicitRoundId !== undefined) return explicitRoundId;
  const ledger = loadLedger(repoRoot);
  if (ledger.activeRoundId === undefined) return undefined;
  if (!existsSync(checkpointFilePath(repoRoot, ledger.activeRoundId))) {
    return undefined;
  }
  const activeCp = loadCheckpoint(repoRoot, ledger.activeRoundId);
  if (activeCp.committed === true || activeCp.rolledBack === true) {
    return undefined;
  }
  return ledger.activeRoundId;
}

function readBackedUpPkgName(
  repoRoot: string,
  roundId: string | undefined,
  srcDir: string,
): string {
  if (roundId === undefined) return '';
  try {
    const cp = loadCheckpoint(repoRoot, roundId);
    const entry = cp.backups.find(
      (b) => b.relPath === `${srcDir}/package.json`,
    );
    if (entry?.backupAbsPath !== undefined && existsSync(entry.backupAbsPath)) {
      const parsed = JSON.parse(readFileSync(entry.backupAbsPath, 'utf8')) as {
        name?: unknown;
      };
      if (typeof parsed.name === 'string') return parsed.name;
    }
  } catch {
    // 忽略无法读取的旧快照
  }
  return '';
}

export function cmdVerifyRound(
  argv: readonly string[],
  repoRoot: string,
): void {
  const rawDir = getFlag(argv, '--dir')?.trim();
  const roundId = getFlag(argv, '--round')?.trim();
  const modeRaw = getFlag(argv, '--mode')?.trim();
  const explicitSources = splitCsv(getFlag(argv, '--sources'));
  if (!rawDir) {
    process.stderr.write(`${formatUsage('verify-round')}\n`);
    process.exit(2);
  }
  const dir = assertInsideRepo(repoRoot, rawDir, '--dir');

  if (
    modeRaw !== undefined &&
    modeRaw !== 'extract' &&
    modeRaw !== 'residue' &&
    modeRaw !== 'consolidate'
  ) {
    process.stderr.write(
      `verify-round 不支持的 --mode "${modeRaw}", 仅允许 extract | residue | consolidate\n`,
    );
    process.exit(2);
  }

  let effectiveMode: Exclude<RoundMode, 'reabsorb'> =
    modeRaw === 'residue' || modeRaw === 'consolidate' ? modeRaw : 'extract';
  const targetRoundId = resolveActiveVerifyRoundId(repoRoot, roundId);
  let cpSources: string[] = [];
  if (targetRoundId !== undefined) {
    const cpMode = assertRoundCheckpointMatch(repoRoot, targetRoundId, {
      expectedDir: dir,
    });
    if (cpMode === 'reabsorb') {
      process.stderr.write(
        `轮次 ${targetRoundId} 为 reabsorb 模式, 请改用 verify-reabsorb\n`,
      );
      process.exit(1);
    }
    if (modeRaw !== undefined && modeRaw !== cpMode) {
      process.stderr.write(
        `活跃轮次 ${targetRoundId} 模式 (${cpMode}) 与验证参数 --mode ${modeRaw} 不一致\n`,
      );
      process.exit(1);
    }
    effectiveMode = cpMode;
    cpSources =
      loadCheckpoint(repoRoot, targetRoundId).consolidateSources ?? [];
  }

  const graph = buildWorkspaceGraph(repoRoot);
  if (effectiveMode === 'extract' || effectiveMode === 'consolidate') {
    const staticLint = lintExtractedPackage(repoRoot, graph, dir, {
      verifyPack: false,
    });
    const violations = [...staticLint.violations];
    if (effectiveMode === 'consolidate') {
      const sources = (
        explicitSources.length > 0 ? explicitSources : cpSources
      ).map((s) => assertInsideRepo(repoRoot, s, '--sources'));
      const retiredSources = sources.filter((s) => s !== dir);
      if (retiredSources.length === 0) {
        violations.push(
          'consolidate 模式须至少提供 1 个已退役的旧源包目录 (--sources 或活跃检查点记录)',
        );
      }
      for (const oldDir of retiredSources) {
        const oldName = readBackedUpPkgName(repoRoot, targetRoundId, oldDir);
        verifyStaticCleanup(repoRoot, graph, oldName, oldDir, violations);
      }
    }
    if (violations.length > 0) {
      writeOut({
        ok: false,
        phase:
          effectiveMode === 'consolidate' ? 'consolidate-lint' : 'essence-lint',
        violations,
      });
      process.exit(1);
    }
  }

  if (hasFlag(argv, '--skip-ci')) {
    writeOut({ ok: true, phase: `${effectiveMode}-lint-only`, dir });
    return;
  }

  runWorkspaceCiVerify(repoRoot, 'verify-round');

  if (effectiveMode === 'extract' || effectiveMode === 'consolidate') {
    const packLint = lintExtractedPackage(repoRoot, graph, dir, {
      verifyPack: true,
    });
    if (!packLint.passed) {
      writeOut({
        ok: false,
        phase: 'npm-pack-dry-run',
        violations: packLint.violations,
      });
      process.exit(1);
    }
  }

  const phaseByMode = {
    residue: 'residue-ci-verified',
    consolidate: 'consolidate-ci-and-pack-verify',
    extract: 'full-ci-and-pack-verify',
  } as const;
  writeOut({
    ok: true,
    phase: phaseByMode[effectiveMode],
    dir,
  });
}

export function cmdVerifyReabsorb(
  argv: readonly string[],
  repoRoot: string,
): void {
  const name = getFlag(argv, '--name')?.trim();
  const rawDir = getFlag(argv, '--dir')?.trim();
  const roundId = getFlag(argv, '--round')?.trim();
  const intoPath = getFlag(argv, '--into')?.trim();
  const unused = hasFlag(argv, '--unused');
  if (!name || !rawDir) {
    process.stderr.write(`${formatUsage('verify-reabsorb')}\n`);
    process.exit(2);
  }
  if (unused && intoPath !== undefined && intoPath !== '') {
    process.stderr.write(
      '参数冲突: --unused (零消费者退役) 与 --into (独立内联目标) 不得同时使用\n',
    );
    process.exit(2);
  }
  const dir = assertInsideRepo(repoRoot, rawDir, '--dir');
  const safeInto =
    intoPath !== undefined && intoPath !== ''
      ? assertInsideRepo(repoRoot, intoPath, '--into')
      : undefined;

  assertReabsorbCheckpointMatch(repoRoot, {
    roundId,
    expectedPkgName: name,
    expectedDir: dir,
    intoPath: safeInto,
  });

  const graph = buildWorkspaceGraph(repoRoot);
  const lint = lintReabsorbedTarget(repoRoot, graph, name, dir, {
    intoPath: safeInto,
    unused,
  });
  if (!lint.passed) {
    writeOut({
      ok: false,
      phase: 'reabsorb-module-lint',
      violations: lint.violations,
    });
    process.exit(1);
  }

  if (!hasFlag(argv, '--skip-ci')) {
    runWorkspaceCiVerify(repoRoot, 'verify-reabsorb');
  }
  writeOut({
    ok: true,
    phase: 'reabsorb-verified',
    name,
    dir,
    into: safeInto ?? null,
    unused,
  });
}

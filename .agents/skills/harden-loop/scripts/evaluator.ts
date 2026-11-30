/**
 * 确定性门禁裁判与轮次留退执行器 (`evaluate` / `recover`):
 * - 范围围栏检查 (严防污染 target 之外的业务包或 AGENTS.md);
 * - 联动 gate-runner 执行门禁链、严格先红后绿双跑物理验真与可选本地原子提交;
 * - 连续 2 次评估失败 (或传 --auto-revert) 自动按基线快照无损回滚。
 */
import { join } from 'node:path';

import {
  assertInsideRepo,
  diffTargetAgainstBaseline,
  parsePorcelainPath,
  readGitStatusLines,
  restoreTargetFromSnapshot,
  sha256File,
} from './fs-guard.ts';
import {
  createScopedLocalCommit,
  detectTargetGates,
  executeGate,
  verifyRedBeforeGreen,
} from './gate-runner.ts';
import {
  evaluateStopping,
  loadHardenLedger,
  loadRoundState,
  saveHardenLedger,
  saveRoundState,
} from './ledger-store.ts';
import {
  buildDeterministicSlices,
  computeRippleFiles,
  inspectTarget,
  isProductionCodeFile,
  isTestFile,
} from './target-discovery.ts';
import type {
  GateStepResult,
  HardenLedger,
  RedBeforeGreenProof,
  RoundState,
  StoppingEvaluation,
} from './types.ts';

export { detectTargetGates };

export interface EvaluateInput {
  repoRoot: string;
  targetRel: string;
  roundId: string;
  summary: string;
  surfaceIds: string[];
  allowNoRedTest: boolean;
  noCommit: boolean;
  commitMessage?: string;
  autoRevert: boolean;
}

export interface EvaluateResult {
  ok: boolean;
  verdict: 'KEEP' | 'FIX_NEEDED' | 'ROLLED_BACK' | 'SCOPE_VIOLATION';
  roundId: string;
  reason: string;
  touchedFiles: string[];
  outOfScopeFiles: string[];
  gates: GateStepResult[];
  redBeforeGreen: RedBeforeGreenProof | null;
  commitHash: string | null;
  stopping: StoppingEvaluation;
}

interface FailHandleParams {
  repoRoot: string;
  safeTarget: string;
  round: RoundState;
  sliceCount: number;
  reason: string;
  touchedFiles: string[];
  gates: GateStepResult[];
  redBeforeGreen: RedBeforeGreenProof | null;
  autoRevert: boolean;
}

function handleFailureOrRollback(p: FailHandleParams): EvaluateResult {
  p.round.failedEvaluateAttempts += 1;
  const shouldRollback = p.autoRevert || p.round.failedEvaluateAttempts >= 2;
  if (shouldRollback) {
    restoreTargetFromSnapshot(
      p.repoRoot,
      p.safeTarget,
      p.round.snapshotDir,
      p.round.fileBaselineHashes,
    );
    p.round.status = 'ROLLED_BACK';
    p.round.closedAt = new Date().toISOString();
    saveRoundState(p.repoRoot, p.safeTarget, p.round);

    const ledger = loadHardenLedger(p.repoRoot, p.safeTarget);
    ledger.activeRoundId = null;
    saveHardenLedger(ledger);
    return {
      ok: false,
      verdict: 'ROLLED_BACK',
      roundId: p.round.roundId,
      reason: `${p.reason} (已自动按基线快照无损回滚)`,
      touchedFiles: p.touchedFiles,
      outOfScopeFiles: [],
      gates: p.gates,
      redBeforeGreen: p.redBeforeGreen,
      commitHash: null,
      stopping: evaluateStopping(ledger, p.sliceCount),
    };
  }

  saveRoundState(p.repoRoot, p.safeTarget, p.round);
  const ledger = loadHardenLedger(p.repoRoot, p.safeTarget);
  return {
    ok: false,
    verdict: 'FIX_NEEDED',
    roundId: p.round.roundId,
    reason: `${p.reason} (允许 1 次原地修正后重试 evaluate, 再次失败将自动无损回滚)`,
    touchedFiles: p.touchedFiles,
    outOfScopeFiles: [],
    gates: p.gates,
    redBeforeGreen: p.redBeforeGreen,
    commitHash: null,
    stopping: evaluateStopping(ledger, p.sliceCount),
  };
}

function finalizeKeepRound(params: {
  input: EvaluateInput;
  safeTarget: string;
  ledger: HardenLedger;
  round: RoundState;
  touchedFiles: string[];
  allCodeFiles: string[];
  sliceCount: number;
  gates: GateStepResult[];
  rbg: RedBeforeGreenProof;
}): EvaluateResult {
  const { input, safeTarget, ledger, round, touchedFiles, rbg } = params;
  const nowIso = new Date().toISOString();
  const resolvedSurfaceIds = new Set<string>(input.surfaceIds);
  for (const surf of round.surfaces) {
    if (
      touchedFiles.includes(surf.file) &&
      round.dispositions[surf.id] === undefined
    ) {
      resolvedSurfaceIds.add(surf.id);
    }
  }
  for (const sid of resolvedSurfaceIds) {
    const surf = round.surfaces.find((s) => s.id === sid);
    if (surf !== undefined) {
      round.dispositions[sid] = {
        surfaceId: sid,
        file: surf.file,
        category: surf.category,
        verdict: 'FIXED',
        reason: input.summary,
        fileSha256AtDecision: sha256File(join(input.repoRoot, surf.file)),
        recordedAt: nowIso,
      };
    }
  }

  for (const disp of Object.values(round.dispositions)) {
    if (disp.verdict === 'DEFERRED' || disp.verdict === 'WONTFIX') {
      ledger.historyBySurfaceId[disp.surfaceId] = {
        surfaceId: disp.surfaceId,
        file: disp.file,
        category: disp.category,
        verdict: disp.verdict,
        reason: disp.reason,
        upgradeTrigger: disp.upgradeTrigger,
        counterEvidence: disp.counterEvidence,
        fileSha256AtDecision: disp.fileSha256AtDecision,
        recordedAt: disp.recordedAt,
        roundId: round.roundId,
      };
    }
  }

  const commitMsg =
    input.commitMessage ??
    `fix: 加固 ${safeTarget} (${input.summary.slice(0, 60)})`;
  const commitHash = input.noCommit
    ? null
    : createScopedLocalCommit(input.repoRoot, touchedFiles, commitMsg);

  round.status = 'KEEP';
  round.closedAt = nowIso;
  round.summary = input.summary;
  round.touchedFiles = touchedFiles;
  round.commitHash = commitHash ?? undefined;
  round.redBeforeGreen = rbg;
  saveRoundState(input.repoRoot, safeTarget, round);

  ledger.roundsExecuted += 1;
  ledger.cleanStreak = 0;
  ledger.lastSliceIndex = round.sliceIndex;
  ledger.activeRoundId = null;
  ledger.pendingRippleFiles = computeRippleFiles(
    input.repoRoot,
    params.allCodeFiles,
    touchedFiles,
  );
  ledger.fixedRecords.push({
    roundId: round.roundId,
    roundNumber: round.roundNumber,
    sliceIndex: round.sliceIndex,
    summary: input.summary,
    surfaceIds: [...resolvedSurfaceIds].sort(),
    touchedFiles,
    commitHash,
    redBeforeGreenVerified: rbg.redConfirmed,
    recordedAt: nowIso,
  });
  saveHardenLedger(ledger);

  return {
    ok: true,
    verdict: 'KEEP',
    roundId: round.roundId,
    reason: '全部门禁与先红后绿校验通过, 本轮加固已留存',
    touchedFiles,
    outOfScopeFiles: [],
    gates: params.gates,
    redBeforeGreen: rbg,
    commitHash,
    stopping: evaluateStopping(ledger, params.sliceCount),
  };
}

/** 执行 evaluate 全流程 */
export function runEvaluateCommand(input: EvaluateInput): EvaluateResult {
  const safeTarget = assertInsideRepo(
    input.repoRoot,
    input.targetRel,
    '--target',
  );
  const ledger = loadHardenLedger(input.repoRoot, safeTarget);
  if (ledger.activeRoundId !== input.roundId) {
    throw new Error(
      `轮次 ${input.roundId} 非当前活跃轮次 (activeRoundId=${ledger.activeRoundId ?? 'null'})`,
    );
  }
  const round = loadRoundState(input.repoRoot, safeTarget, input.roundId);
  if (round.status !== 'ACTIVE') {
    throw new Error(`轮次 ${input.roundId} 已结束 (status=${round.status})`);
  }

  const targetInfo = inspectTarget(input.repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    input.repoRoot,
    targetInfo.prodFiles,
    targetInfo.testFiles,
    targetInfo.contractFiles,
  );

  const baselineSet = new Set(round.baselineGitStatus);
  const currentGit = readGitStatusLines(input.repoRoot);
  const outOfScope = currentGit
    .filter((line) => !baselineSet.has(line))
    .map(parsePorcelainPath)
    .filter((p) => p !== safeTarget && !p.startsWith(`${safeTarget}/`));
  if (outOfScope.length > 0) {
    return {
      ok: false,
      verdict: 'SCOPE_VIOLATION',
      roundId: round.roundId,
      reason: `检测到越界改动目标目录 (${safeTarget}) 之外的文件: ${outOfScope.join(', ')}`,
      touchedFiles: [],
      outOfScopeFiles: outOfScope,
      gates: [],
      redBeforeGreen: null,
      commitHash: null,
      stopping: evaluateStopping(ledger, slices.length),
    };
  }

  const diff = diffTargetAgainstBaseline(
    input.repoRoot,
    safeTarget,
    round.fileBaselineHashes,
  );
  if (diff.all.length === 0) {
    throw new Error(
      `目标目录 ${safeTarget} 无任何改动, 若为纯复核轮请运行 close-round`,
    );
  }

  const prodChanged = diff.all.filter(isProductionCodeFile);
  const testChanged = diff.all.filter(isTestFile);
  const docChanged = diff.all.filter(
    (f) => !isProductionCodeFile(f) && !isTestFile(f),
  );

  if (
    prodChanged.length > 0 &&
    testChanged.length === 0 &&
    !input.allowNoRedTest
  ) {
    return handleFailureOrRollback({
      repoRoot: input.repoRoot,
      safeTarget,
      round,
      sliceCount: slices.length,
      reason:
        '修改了生产源码但未新增/更新确定性回归测试 (如属纯静态/注释改动请显式传 --allow-no-red-test)',
      touchedFiles: diff.all,
      gates: [],
      redBeforeGreen: null,
      autoRevert: input.autoRevert,
    });
  }

  const gates = detectTargetGates(
    input.repoRoot,
    targetInfo.meta,
    docChanged.length > 0,
  );
  const gateResults: GateStepResult[] = [];
  for (const gate of gates) {
    const res = executeGate(input.repoRoot, gate);
    gateResults.push(res);
    if (!res.passed) {
      return handleFailureOrRollback({
        repoRoot: input.repoRoot,
        safeTarget,
        round,
        sliceCount: slices.length,
        reason: `门禁 ${res.name} 失败 (exit=${res.exitCode})`,
        touchedFiles: diff.all,
        gates: gateResults,
        redBeforeGreen: null,
        autoRevert: input.autoRevert,
      });
    }
  }

  let rbg: RedBeforeGreenProof;
  if (prodChanged.length === 0) {
    rbg = {
      mode: 'skipped-no-prod-change',
      testedFiles: testChanged,
      redConfirmed: false,
      redExitCode: null,
      redOutputExcerpt: '',
    };
  } else if (input.allowNoRedTest) {
    rbg = {
      mode: 'skipped-by-flag',
      testedFiles: testChanged,
      redConfirmed: false,
      redExitCode: null,
      redOutputExcerpt: '',
    };
  } else {
    rbg = verifyRedBeforeGreen(input.repoRoot, round, prodChanged, testChanged);
    if (!rbg.redConfirmed) {
      return handleFailureOrRollback({
        repoRoot: input.repoRoot,
        safeTarget,
        round,
        sliceCount: slices.length,
        reason: `先红后绿验真失败: 临时还原旧生产代码后, 变更测试 (${testChanged.join(', ')}) 依然通过 (exit=0), 说明回归测试未真正捕获缺陷`,
        touchedFiles: diff.all,
        gates: gateResults,
        redBeforeGreen: rbg,
        autoRevert: input.autoRevert,
      });
    }
  }

  return finalizeKeepRound({
    input,
    safeTarget,
    ledger,
    round,
    touchedFiles: diff.all,
    allCodeFiles: [...targetInfo.prodFiles, ...targetInfo.testFiles],
    sliceCount: slices.length,
    gates: gateResults,
    rbg,
  });
}

/** 原子恢复当前/指定活跃轮次基线并解锁 */
export function runRecoverCommand(
  repoRoot: string,
  targetRel: string,
  explicitRoundId?: string,
): {
  ok: true;
  roundId: string;
  restored: string[];
  removed: string[];
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const ledger = loadHardenLedger(repoRoot, safeTarget);
  const roundId = explicitRoundId ?? ledger.activeRoundId;
  if (!roundId) {
    throw new Error(`目标 ${safeTarget} 当前无活跃轮次需要恢复`);
  }
  const round = loadRoundState(repoRoot, safeTarget, roundId);
  if (round.status === 'KEEP' || round.status === 'CLEAN_CLOSED') {
    throw new Error(`轮次 ${roundId} 已结案 (${round.status}), 禁止回滚`);
  }
  if (round.status === 'ROLLED_BACK') {
    throw new Error(`轮次 ${roundId} 已回滚过, 禁止重复回滚以免覆盖后续改动`);
  }

  const { restored, removed } = restoreTargetFromSnapshot(
    repoRoot,
    safeTarget,
    round.snapshotDir,
    round.fileBaselineHashes,
  );
  round.status = 'ROLLED_BACK';
  round.closedAt = new Date().toISOString();
  saveRoundState(repoRoot, safeTarget, round);

  if (ledger.activeRoundId === roundId) {
    ledger.activeRoundId = null;
    saveHardenLedger(ledger);
  }
  return { ok: true, roundId, restored, removed };
}

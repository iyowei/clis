/**
 * harden-loop 状态机编排器: `status` / `scan` / `begin-round` / `close-round` / `report`。
 */
import { existsSync } from 'node:fs';

import {
  assertInsideRepo,
  captureTargetSnapshot,
  diffTargetAgainstBaseline,
  readGitStatusLines,
} from './fs-guard.ts';
import {
  evaluateStopping,
  getRoundFilePath,
  getSnapshotDirPath,
  loadHardenLedger,
  loadRoundState,
  partitionHistoricalSurfaces,
  saveHardenLedger,
  saveRoundState,
} from './ledger-store.ts';
import { scanAttackSurfaces } from './surface-scanner.ts';
import { buildDeterministicSlices, inspectTarget } from './target-discovery.ts';
import type {
  AttackSurface,
  FixedRecord,
  HistoricalSurfaceEntry,
  ReeligibleItem,
  RoundState,
  SlicePlan,
  StoppingEvaluation,
  TargetMetadata,
} from './types.ts';

function getActiveRoundSummary(
  repoRoot: string,
  targetRel: string,
  activeRoundId: string | null,
): {
  roundId: string;
  sliceIndex: number;
  sliceLabel: string;
  openSurfacesCount: number;
  probesExecutedCount: number;
  missingFile: boolean;
} | null {
  if (activeRoundId === null) return null;
  const p = getRoundFilePath(repoRoot, targetRel, activeRoundId);
  if (!existsSync(p)) {
    return {
      roundId: activeRoundId,
      sliceIndex: 0,
      sliceLabel: 'missing',
      openSurfacesCount: 0,
      probesExecutedCount: 0,
      missingFile: true,
    };
  }
  const r = loadRoundState(repoRoot, targetRel, activeRoundId);
  const openSurfacesCount = r.surfaces.filter(
    (s) => r.dispositions[s.id] === undefined,
  ).length;
  return {
    roundId: r.roundId,
    sliceIndex: r.sliceIndex,
    sliceLabel: r.sliceLabel,
    openSurfacesCount,
    probesExecutedCount: r.probes.length,
    missingFile: false,
  };
}

export function runStatusCommand(
  repoRoot: string,
  targetRel: string,
  maxRoundsOverride?: number,
): {
  schemaVersion: 1;
  target: TargetMetadata;
  slices: SlicePlan[];
  nextSliceIndex: number;
  stopping: StoppingEvaluation;
  activeRound: ReturnType<typeof getActiveRoundSummary>;
  pendingRippleFiles: string[];
  fixedCount: number;
  lockedCount: number;
  reeligibleItems: ReeligibleItem[];
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const info = inspectTarget(repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    repoRoot,
    info.prodFiles,
    info.testFiles,
    info.contractFiles,
  );
  const ledger = loadHardenLedger(repoRoot, safeTarget, maxRoundsOverride);
  const hist = partitionHistoricalSurfaces(repoRoot, ledger);
  const nextSliceIndex = (ledger.lastSliceIndex % slices.length) + 1;

  return {
    schemaVersion: 1,
    target: info.meta,
    slices,
    nextSliceIndex,
    stopping: evaluateStopping(ledger, slices.length),
    activeRound: getActiveRoundSummary(
      repoRoot,
      safeTarget,
      ledger.activeRoundId,
    ),
    pendingRippleFiles: ledger.pendingRippleFiles,
    fixedCount: ledger.fixedRecords.length,
    lockedCount: hist.locked.length,
    reeligibleItems: hist.reeligible,
  };
}

export function runScanCommand(
  repoRoot: string,
  targetRel: string,
  options: {
    sliceIndex?: number;
    includeCoverage?: boolean;
    includeCliFuzz?: boolean;
  } = {},
): {
  schemaVersion: 1;
  target: TargetMetadata;
  slices: SlicePlan[];
  activeSurfaces: AttackSurface[];
  lockedSurfaceIds: string[];
  reeligibleItems: ReeligibleItem[];
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const info = inspectTarget(repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    repoRoot,
    info.prodFiles,
    info.testFiles,
    info.contractFiles,
  );
  if (
    options.sliceIndex !== undefined &&
    (options.sliceIndex < 1 || options.sliceIndex > slices.length)
  ) {
    throw new Error(
      `--slice 超出有效范围 (1..${slices.length}), 收到 ${options.sliceIndex}`,
    );
  }
  const ledger = loadHardenLedger(repoRoot, safeTarget);
  const allSurfaces = scanAttackSurfaces(info.meta, slices, info.allFiles, {
    onlySlice: options.sliceIndex,
    includeCoverage: options.includeCoverage,
    includeCliFuzz: options.includeCliFuzz,
  });
  const hist = partitionHistoricalSurfaces(repoRoot, ledger, allSurfaces);
  const activeSurfaces = allSurfaces.filter((s) => !hist.lockedIds.has(s.id));

  return {
    schemaVersion: 1,
    target: info.meta,
    slices,
    activeSurfaces,
    lockedSurfaceIds: [...hist.lockedIds].sort(),
    reeligibleItems: hist.reeligible,
  };
}

export function runBeginRoundCommand(
  repoRoot: string,
  targetRel: string,
  options: {
    sliceIndex?: number;
    maxRounds?: number;
    includeCoverage?: boolean;
    includeCliFuzz?: boolean;
  } = {},
): {
  schemaVersion: 1;
  roundId: string;
  roundNumber: number;
  slice: SlicePlan;
  rippleFiles: string[];
  filesToRead: string[];
  surfaces: AttackSurface[];
  reeligibleItems: ReeligibleItem[];
  stopping: StoppingEvaluation;
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const info = inspectTarget(repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    repoRoot,
    info.prodFiles,
    info.testFiles,
    info.contractFiles,
  );
  const ledger = loadHardenLedger(repoRoot, safeTarget, options.maxRounds);

  if (ledger.activeRoundId !== null) {
    const activePath = getRoundFilePath(
      repoRoot,
      safeTarget,
      ledger.activeRoundId,
    );
    if (existsSync(activePath)) {
      const existing = loadRoundState(
        repoRoot,
        safeTarget,
        ledger.activeRoundId,
      );
      if (existing.status === 'ACTIVE') {
        throw new Error(
          `存在尚未结案的活跃轮次 (${ledger.activeRoundId}), 请先 evaluate / close-round / recover`,
        );
      }
    }
  }

  const chosenIndex =
    options.sliceIndex ?? (ledger.lastSliceIndex % slices.length) + 1;
  const slice = slices.find((s) => s.sliceIndex === chosenIndex);
  if (slice === undefined) {
    throw new Error(
      `--slice 超出有效范围 (1..${slices.length}), 收到 ${chosenIndex}`,
    );
  }

  const rawSurfaces = scanAttackSurfaces(info.meta, slices, info.allFiles, {
    onlySlice: chosenIndex,
    includeCoverage: options.includeCoverage,
    includeCliFuzz: options.includeCliFuzz,
  });
  const hist = partitionHistoricalSurfaces(repoRoot, ledger, rawSurfaces);
  const activeSurfaces = rawSurfaces.filter((s) => !hist.lockedIds.has(s.id));

  const roundNumber = ledger.roundsExecuted + 1;
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const suffix = Math.random().toString(36).slice(2, 6);
  const roundId = `r${roundNumber}-s${chosenIndex}-${stamp}-${suffix}`;
  const snapshotDir = getSnapshotDirPath(repoRoot, safeTarget, roundId);
  const baselineHashes = captureTargetSnapshot(
    repoRoot,
    safeTarget,
    snapshotDir,
  );
  const baselineGitStatus = readGitStatusLines(repoRoot);

  const rippleFiles = ledger.pendingRippleFiles.filter((f) =>
    info.allFiles.includes(f),
  );
  const filesToRead = [...new Set([...slice.allFiles, ...rippleFiles])].sort();

  const roundState: RoundState = {
    roundId,
    roundNumber,
    sliceIndex: chosenIndex,
    sliceLabel: slice.label,
    startedAt: new Date().toISOString(),
    status: 'ACTIVE',
    snapshotDir,
    baselineGitStatus,
    filesInSlice: slice.allFiles,
    rippleFiles,
    fileBaselineHashes: baselineHashes,
    surfaces: activeSurfaces,
    probes: [],
    dispositions: {},
    failedEvaluateAttempts: 0,
  };

  saveRoundState(repoRoot, safeTarget, roundState);
  ledger.activeRoundId = roundId;
  saveHardenLedger(ledger);

  return {
    schemaVersion: 1,
    roundId,
    roundNumber,
    slice,
    rippleFiles,
    filesToRead,
    surfaces: activeSurfaces,
    reeligibleItems: hist.reeligible,
    stopping: evaluateStopping(ledger, slices.length),
  };
}

/** 关闭零改动复核轮: 物理强验无残留代码改动、零未核销攻击面且至少实跑 1 条合格对抗探针 */
export function runCloseRoundCommand(
  repoRoot: string,
  targetRel: string,
  roundId: string,
  note: string,
): {
  ok: true;
  verdict: 'CLEAN_CLOSED';
  roundId: string;
  probesExecuted: number;
  disposedSurfaces: number;
  stopping: StoppingEvaluation;
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const ledger = loadHardenLedger(repoRoot, safeTarget);
  if (ledger.activeRoundId !== roundId) {
    throw new Error(
      `轮次 ${roundId} 非当前活跃轮次 (activeRoundId=${ledger.activeRoundId ?? 'null'})`,
    );
  }
  const round = loadRoundState(repoRoot, safeTarget, roundId);
  if (round.status !== 'ACTIVE') {
    throw new Error(`轮次 ${roundId} 已结束 (status=${round.status})`);
  }

  const diff = diffTargetAgainstBaseline(
    repoRoot,
    safeTarget,
    round.fileBaselineHashes,
  );
  if (diff.all.length > 0) {
    throw new Error(
      `检测到目标目录存在未结算改动 (${diff.all.join(', ')}), 含改动轮次必须运行 evaluate 或 recover, 禁止 close-round`,
    );
  }

  const openSurfaces = round.surfaces.filter(
    (s) => round.dispositions[s.id] === undefined,
  );
  if (openSurfaces.length > 0) {
    const preview = openSurfaces
      .slice(0, 5)
      .map((s) => `${s.id} (${s.category} ${s.file}:${s.line})`)
      .join('; ');
    throw new Error(
      `尚有 ${openSurfaces.length} 条必检攻击面未核销, 禁止关闭洁净轮: ${preview}`,
    );
  }

  const passedProbes = round.probes.filter((p) => p.passedExpectation);
  if (passedProbes.length === 0) {
    throw new Error(
      '反伪收敛门禁拦截: 本轮尚未通过 record-probe 实跑任何满足预期的可执行对抗探针, 禁止仅凭静态扫读递增 cleanStreak',
    );
  }

  const info = inspectTarget(repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    repoRoot,
    info.prodFiles,
    info.testFiles,
    info.contractFiles,
  );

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

  round.status = 'CLEAN_CLOSED';
  round.closedAt = new Date().toISOString();
  round.summary = note;
  saveRoundState(repoRoot, safeTarget, round);

  ledger.roundsExecuted += 1;
  ledger.cleanStreak += 1;
  ledger.lastSliceIndex = round.sliceIndex;
  ledger.activeRoundId = null;
  ledger.pendingRippleFiles = [];
  saveHardenLedger(ledger);

  return {
    ok: true,
    verdict: 'CLEAN_CLOSED',
    roundId: round.roundId,
    probesExecuted: round.probes.length,
    disposedSurfaces: Object.keys(round.dispositions).length,
    stopping: evaluateStopping(ledger, slices.length),
  };
}

export function runReportCommand(
  repoRoot: string,
  targetRel: string,
): {
  schemaVersion: 1;
  target: TargetMetadata;
  stopping: StoppingEvaluation;
  fixedRecords: FixedRecord[];
  deferredPool: HistoricalSurfaceEntry[];
  wontFixTable: HistoricalSurfaceEntry[];
  reeligibleItems: ReeligibleItem[];
} {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const info = inspectTarget(repoRoot, safeTarget);
  const slices = buildDeterministicSlices(
    repoRoot,
    info.prodFiles,
    info.testFiles,
    info.contractFiles,
  );
  const ledger = loadHardenLedger(repoRoot, safeTarget);
  const hist = partitionHistoricalSurfaces(repoRoot, ledger);
  const allHistory = Object.values(ledger.historyBySurfaceId).sort((a, b) =>
    a.surfaceId.localeCompare(b.surfaceId),
  );

  return {
    schemaVersion: 1,
    target: info.meta,
    stopping: evaluateStopping(ledger, slices.length),
    fixedRecords: ledger.fixedRecords,
    deferredPool: allHistory.filter((h) => h.verdict === 'DEFERRED'),
    wontFixTable: allHistory.filter((h) => h.verdict === 'WONTFIX'),
    reeligibleItems: hist.reeligible,
  };
}

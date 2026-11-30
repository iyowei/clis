/**
 * 持久化抽取/回收/残余清理台账与 ~/tmp 隔离的单轮事务备份回滚引擎:
 * - 按仓库路径哈希彻底隔离存储 `ledger.json` 与 `last-scan.json`;
 * - `assertInsideRepo` 严格封死任意 `../` 仓外路径穿越删改风险;
 * - 损坏 JSON 明确报人话诊断 (禁止裸抛栈混淆问题), 提交与回滚严格绑定轮次生命周期。
 */
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  rmSync,
  statSync,
} from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';

import { assertInsideRepo } from './fs-utils.ts';
import {
  checkpointFilePath,
  getLastScanPath,
  getLedgerPath,
  loadCheckpoint,
  loadLedger,
  resolveHomeTmpBase,
  saveCheckpoint,
  saveLedger,
} from './ledger-store.ts';
import type {
  DegeneratedLibFinding,
  DegenerationWatch,
  ExtractLedger,
  LedgerRecord,
  RoundCheckpoint,
} from './types.ts';

export {
  checkpointFilePath,
  getLastScanPath,
  getLedgerPath,
  loadCheckpoint,
  loadLedger,
  resolveHomeTmpBase,
  saveLedger,
};

/** 写入台账记录: 严密保留既有冷静期 watches, 并在提交完成时校验/核销活跃轮次状态 */
export function upsertLedgerRecord(
  repoRoot: string,
  record: LedgerRecord,
  incrementRound: boolean,
  closeRoundId?: string,
): ExtractLedger {
  const ledger = loadLedger(repoRoot);
  let nextActiveRoundId = ledger.activeRoundId;

  if (incrementRound) {
    const targetCloseId = closeRoundId ?? ledger.activeRoundId;
    if (targetCloseId !== undefined) {
      const cp = loadCheckpoint(repoRoot, targetCloseId);
      if (cp.committed === true) {
        throw new Error(`轮次 ${targetCloseId} 已提交完成, 不可重复提交`);
      }
      if (cp.rolledBack === true) {
        throw new Error(`轮次 ${targetCloseId} 已回滚作废, 禁止再行提交`);
      }
      cp.committed = true;
      saveCheckpoint(cp);
      if (nextActiveRoundId === targetCloseId) nextActiveRoundId = undefined;
    }
  }

  const nextRecords = ledger.records.filter(
    (r) => r.fingerprint !== record.fingerprint,
  );
  nextRecords.push(record);

  let nextWatches = ledger.degenerationWatches;
  if (
    record.status === 'reabsorbed' &&
    record.packageName !== undefined &&
    nextWatches !== undefined &&
    nextWatches[record.packageName] !== undefined
  ) {
    nextWatches = { ...nextWatches };
    delete nextWatches[record.packageName];
  }

  const updated: ExtractLedger = {
    schemaVersion: 1,
    roundsExecuted: incrementRound
      ? ledger.roundsExecuted + 1
      : ledger.roundsExecuted,
    activeRoundId: nextActiveRoundId,
    records: nextRecords,
    degenerationWatches: nextWatches,
  };
  saveLedger(repoRoot, updated);
  return updated;
}

/** 同步退化观察计时器: 恢复 >=2 产品域时自动清除 watch 与其过时豁免 */
export function syncDegenerationWatches(
  repoRoot: string,
  findings: readonly DegeneratedLibFinding[],
): { added: number; cleared: number; activeWatches: number } {
  const ledger = loadLedger(repoRoot);
  const prev = ledger.degenerationWatches ?? {};
  const next: Record<string, DegenerationWatch> = {};

  for (const finding of findings) {
    if (finding.kind !== 'private-lib') continue;
    next[finding.pkgName] = {
      pkgName: finding.pkgName,
      fingerprint: finding.fingerprint,
      watchKind:
        finding.transitiveConsumerDomains.length === 0
          ? 'zero-consumer'
          : 'single-domain',
      firstObservedAt: finding.firstObservedAt ?? new Date().toISOString(),
      consumerSignature: finding.transitiveBusinessConsumers.join(','),
    };
  }

  let added = 0;
  let cleared = 0;
  const clearedFps = new Set<string>();
  for (const k of Object.keys(next)) {
    if (prev[k] === undefined) added += 1;
  }
  for (const [k, w] of Object.entries(prev)) {
    if (next[k] === undefined) {
      cleared += 1;
      clearedFps.add(w.fingerprint);
    }
  }

  const nextRecords =
    clearedFps.size > 0
      ? ledger.records.filter(
          (r) => !(r.status === 'deferred' && clearedFps.has(r.fingerprint)),
        )
      : ledger.records;

  if (
    JSON.stringify(prev) !== JSON.stringify(next) ||
    nextRecords.length !== ledger.records.length
  ) {
    saveLedger(repoRoot, {
      ...ledger,
      records: nextRecords,
      degenerationWatches: next,
    });
  }
  return { added, cleared, activeWatches: Object.keys(next).length };
}

function collectDirFiles(repoRoot: string, dirRel: string): string[] {
  const safeRel = assertInsideRepo(repoRoot, dirRel, 'collectDirFiles');
  const absDir = join(repoRoot, safeRel);
  if (!existsSync(absDir) || !statSync(absDir).isDirectory()) return [];
  const out: string[] = [];
  const walk = (cur: string): void => {
    for (const entry of readdirSync(cur, { withFileTypes: true })) {
      if (
        entry.name === 'node_modules' ||
        entry.name === 'dist' ||
        entry.name === '.git'
      ) {
        continue;
      }
      const abs = join(cur, entry.name);
      if (entry.isDirectory()) walk(abs);
      else if (entry.isFile()) {
        out.push(relative(repoRoot, abs).replaceAll('\\', '/'));
      }
    }
  };
  walk(absDir);
  return out.sort();
}

const COMPANION_TEST_EXTS = [
  '.test.ts',
  '.test.tsx',
  '.test.mts',
  '.spec.ts',
  '.spec.tsx',
  '.spec.mts',
] as const;

function collectExistingCompanionTests(
  repoRoot: string,
  safeInto: string | undefined,
): string[] {
  if (safeInto === undefined || !/\.(?:ts|tsx|mts)$/.test(safeInto)) return [];
  const stem = safeInto.replace(/\.(?:ts|tsx|mts)$/, '');
  const out: string[] = [];
  for (const ext of COMPANION_TEST_EXTS) {
    const rel = `${stem}${ext}`;
    const abs = join(repoRoot, rel);
    if (existsSync(abs) && statSync(abs).isFile()) out.push(rel);
  }
  return out;
}

export function beginRoundCheckpoint(
  repoRoot: string,
  candidatePkgName: string,
  candidateDir: string,
  preBackupRelPaths: readonly string[],
  mode: 'extract' | 'reabsorb' | 'residue' = 'extract',
  reabsorbInto?: string,
): RoundCheckpoint {
  const safeCandidateDir = assertInsideRepo(repoRoot, candidateDir, '--dir');
  let safeInto: string | undefined;
  if (reabsorbInto !== undefined && reabsorbInto.trim() !== '') {
    safeInto = assertInsideRepo(repoRoot, reabsorbInto, '--into');
  }
  const safeTouches = preBackupRelPaths.map((p) =>
    assertInsideRepo(repoRoot, p, '--touch'),
  );
  if (mode === 'extract' && existsSync(join(repoRoot, safeCandidateDir))) {
    throw new Error(
      `新建目标目录已存在 (${safeCandidateDir}), extract 模式禁止覆盖既有目录 (残余清理请用 --mode residue, 退化回收请用 --mode reabsorb)`,
    );
  }
  if (mode === 'reabsorb') {
    const candAbs = join(repoRoot, safeCandidateDir);
    if (!existsSync(candAbs) || !statSync(candAbs).isDirectory()) {
      throw new Error(
        `待回收旧包目录不存在或非目录 (${safeCandidateDir}), 无法建立无损回滚快照`,
      );
    }
  }

  const ledger = loadLedger(repoRoot);
  if (ledger.activeRoundId !== undefined) {
    const activePath = checkpointFilePath(repoRoot, ledger.activeRoundId);
    if (existsSync(activePath)) {
      const existing = loadCheckpoint(repoRoot, ledger.activeRoundId);
      if (!existing.committed && !existing.rolledBack) {
        throw new Error(
          `存在尚未提交或回滚的活跃轮次 (${ledger.activeRoundId}), 请先 commit-round 或 rollback-round`,
        );
      }
    }
  }

  const extraReabsorbFiles =
    mode === 'reabsorb'
      ? [
          ...collectDirFiles(repoRoot, safeCandidateDir),
          ...collectExistingCompanionTests(repoRoot, safeInto),
        ]
      : [];
  const allTargets = [...new Set([...safeTouches, ...extraReabsorbFiles])];
  for (const relPath of allTargets) {
    const abs = join(repoRoot, relPath);
    if (existsSync(abs) && statSync(abs).isDirectory()) {
      throw new Error(`--touch 仅支持备份单个文件, 不支持目录: ${relPath}`);
    }
  }

  const roundNumber = ledger.roundsExecuted + 1;
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const suffix = Math.random().toString(36).slice(2, 6);
  const roundId = `r${roundNumber}-${mode}-${stamp}-${suffix}`;
  const base = resolveHomeTmpBase(repoRoot);
  const snapshotDir = join(base, 'snapshots', roundId);
  mkdirSync(snapshotDir, { recursive: true });
  mkdirSync(join(base, 'rounds'), { recursive: true });

  const intoPreExisted =
    safeInto !== undefined ? existsSync(join(repoRoot, safeInto)) : false;

  const checkpoint: RoundCheckpoint = {
    roundId,
    mode,
    roundNumber,
    candidatePkgName,
    candidateDir: safeCandidateDir,
    reabsorbInto: safeInto,
    reabsorbIntoPreExisted: intoPreExisted,
    startedAt: new Date().toISOString(),
    repoRoot: resolve(repoRoot),
    snapshotDir,
    baselineFiles: allTargets,
    backups: [],
  };

  for (const relPath of allTargets) {
    recordFileBackup(checkpoint, relPath);
  }
  saveCheckpoint(checkpoint);
  saveLedger(repoRoot, { ...ledger, activeRoundId: roundId });
  return checkpoint;
}

/** 在修改已有文件前或追踪新增文件前登记到本轮检查点 (幂等且强制路径在仓内) */
export function recordFileBackup(
  checkpoint: RoundCheckpoint,
  relPath: string,
): void {
  if (checkpoint.committed === true || checkpoint.rolledBack === true) {
    throw new Error(
      `轮次 ${checkpoint.roundId} 已结束 (committed/rolledBack), 禁止追加备份`,
    );
  }
  const normalized = assertInsideRepo(
    checkpoint.repoRoot,
    relPath,
    'backup-file',
  );
  if (checkpoint.backups.some((b) => b.relPath === normalized)) return;

  const abs = join(checkpoint.repoRoot, normalized);
  if (!existsSync(abs)) {
    checkpoint.backups.push({ relPath: normalized, existed: false });
    saveCheckpoint(checkpoint);
    return;
  }
  if (statSync(abs).isDirectory()) {
    throw new Error(
      `backup-file 仅支持备份单个文件, 不支持目录: ${normalized}`,
    );
  }

  const backupAbsPath = join(checkpoint.snapshotDir, normalized);
  mkdirSync(dirname(backupAbsPath), { recursive: true });
  copyFileSync(abs, backupAbsPath);
  checkpoint.backups.push({
    relPath: normalized,
    existed: true,
    backupAbsPath,
  });
  saveCheckpoint(checkpoint);
}

/** 精确回滚单轮所有修改 (extract 清新建包; reabsorb 还原旧库并清理消费包内新建目标) */
export function rollbackRoundCheckpoint(
  repoRoot: string,
  roundId: string,
): {
  restoredFiles: string[];
  removedCandidateDir: string;
  removedReabsorbInto: string;
} {
  const checkpoint = loadCheckpoint(repoRoot, roundId);
  if (checkpoint.committed === true) {
    throw new Error(`轮次 ${roundId} 已提交完成, 禁止再回滚`);
  }
  if (checkpoint.rolledBack === true) {
    throw new Error(`轮次 ${roundId} 已回滚过, 禁止重复回滚以免覆盖后续改动`);
  }

  // 原子前置校验: 先验证所有目标路径围栏与备份快照完整性, 再改写工作区文件防半回滚
  for (const entry of checkpoint.backups) {
    assertInsideRepo(checkpoint.repoRoot, entry.relPath, 'rollback-entry');
    if (
      entry.existed &&
      (entry.backupAbsPath === undefined ||
        !existsSync(entry.backupAbsPath) ||
        !statSync(entry.backupAbsPath).isFile())
    ) {
      throw new Error(
        `回滚中止: 备份快照缺失或已损坏 (${entry.relPath} -> ${entry.backupAbsPath ?? '未记录'})`,
      );
    }
  }
  if (checkpoint.mode === 'extract') {
    assertInsideRepo(
      checkpoint.repoRoot,
      checkpoint.candidateDir,
      'rollback-candidateDir',
    );
  }
  if (
    checkpoint.mode === 'reabsorb' &&
    checkpoint.reabsorbInto !== undefined &&
    checkpoint.reabsorbInto !== '' &&
    checkpoint.reabsorbIntoPreExisted === false
  ) {
    assertInsideRepo(
      checkpoint.repoRoot,
      checkpoint.reabsorbInto,
      'rollback-reabsorbInto',
    );
  }

  const restoredFiles: string[] = [];
  for (const entry of checkpoint.backups) {
    const safeRel = assertInsideRepo(
      checkpoint.repoRoot,
      entry.relPath,
      'rollback-entry',
    );
    const targetAbs = join(checkpoint.repoRoot, safeRel);
    if (entry.existed && entry.backupAbsPath !== undefined) {
      mkdirSync(dirname(targetAbs), { recursive: true });
      copyFileSync(entry.backupAbsPath, targetAbs);
      restoredFiles.push(safeRel);
    } else if (!entry.existed && existsSync(targetAbs)) {
      rmSync(targetAbs, { force: true });
      restoredFiles.push(`(removed) ${safeRel}`);
    }
  }

  let removedDir = '';
  if (checkpoint.mode === 'extract') {
    const safeCandidate = assertInsideRepo(
      checkpoint.repoRoot,
      checkpoint.candidateDir,
      'rollback-candidateDir',
    );
    const candidateAbs = join(checkpoint.repoRoot, safeCandidate);
    if (existsSync(candidateAbs)) {
      rmSync(candidateAbs, { recursive: true, force: true });
      removedDir = safeCandidate;
    }
  }

  let removedReabsorbInto = '';
  if (
    checkpoint.mode === 'reabsorb' &&
    checkpoint.reabsorbInto !== undefined &&
    checkpoint.reabsorbInto !== '' &&
    checkpoint.reabsorbIntoPreExisted === false
  ) {
    const safeInto = assertInsideRepo(
      checkpoint.repoRoot,
      checkpoint.reabsorbInto,
      'rollback-reabsorbInto',
    );
    const intoAbs = join(checkpoint.repoRoot, safeInto);
    if (existsSync(intoAbs)) {
      rmSync(intoAbs, { recursive: true, force: true });
      removedReabsorbInto = safeInto;
    }
    if (/\.(?:ts|tsx|mts)$/.test(safeInto)) {
      const backedUpPaths = new Set(checkpoint.backups.map((b) => b.relPath));
      const stem = safeInto.replace(/\.(?:ts|tsx|mts)$/, '');
      for (const ext of COMPANION_TEST_EXTS) {
        const testRel = `${stem}${ext}`;
        if (backedUpPaths.has(testRel)) continue;
        const testAbs = join(checkpoint.repoRoot, testRel);
        if (existsSync(testAbs)) rmSync(testAbs, { force: true });
      }
    }
  }

  checkpoint.rolledBack = true;
  saveCheckpoint(checkpoint);

  const ledger = loadLedger(repoRoot);
  if (ledger.activeRoundId === roundId) {
    saveLedger(repoRoot, { ...ledger, activeRoundId: undefined });
  }

  return {
    restoredFiles,
    removedCandidateDir: removedDir,
    removedReabsorbInto,
  };
}

/**
 * ~/tmp/harden-loop/<repoHash>/<targetHash>/ 持久化状态机存储、指纹锁与收敛判定。
 */
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import { sha256File, sha256Hex } from './fs-guard.ts';
import type {
  AttackSurface,
  HardenLedger,
  HistoricalSurfaceEntry,
  ReeligibleItem,
  RoundState,
  StoppingEvaluation,
} from './types.ts';

const VALID_ROUND_ID_RE = /^[a-zA-Z0-9._-]+$/;
export const DEFAULT_MAX_ROUNDS = 18;

export function resolveHardenStateDir(
  repoRoot: string,
  targetRel: string,
): string {
  const override = process.env.HARDEN_LOOP_TMP_BASE?.trim();
  const baseRoot =
    override && override.length > 0
      ? override
      : (() => {
          const home =
            process.env.HOME?.trim() || process.env.USERPROFILE?.trim();
          if (!home) {
            throw new Error(
              '无法定位用户 HOME / USERPROFILE 目录 (禁止退化使用系统 /tmp)',
            );
          }
          return join(home, 'tmp', 'harden-loop');
        })();
  const repoHash = sha256Hex(resolve(repoRoot), 10);
  const targetHash = sha256Hex(targetRel.replaceAll('\\', '/'), 10);
  return join(baseRoot, repoHash, targetHash);
}

export function getLedgerFilePath(repoRoot: string, targetRel: string): string {
  return join(resolveHardenStateDir(repoRoot, targetRel), 'ledger.json');
}

export function getRoundFilePath(
  repoRoot: string,
  targetRel: string,
  roundId: string,
): string {
  if (
    !VALID_ROUND_ID_RE.test(roundId) ||
    roundId === '.' ||
    roundId === '..' ||
    roundId.includes('..')
  ) {
    throw new Error(`非法轮次编号 (${roundId}): 仅允许字母、数字与 ._-`);
  }
  return join(
    resolveHardenStateDir(repoRoot, targetRel),
    'rounds',
    `${roundId}.json`,
  );
}

export function getSnapshotDirPath(
  repoRoot: string,
  targetRel: string,
  roundId: string,
): string {
  getRoundFilePath(repoRoot, targetRel, roundId);
  return join(resolveHardenStateDir(repoRoot, targetRel), 'snapshots', roundId);
}

export function loadHardenLedger(
  repoRoot: string,
  targetRel: string,
  maxRoundsOverride?: number,
): HardenLedger {
  const p = getLedgerFilePath(repoRoot, targetRel);
  if (!existsSync(p)) {
    return {
      schemaVersion: 1,
      repoRoot: resolve(repoRoot),
      targetRel,
      maxRounds: maxRoundsOverride ?? DEFAULT_MAX_ROUNDS,
      roundsExecuted: 0,
      cleanStreak: 0,
      lastSliceIndex: 0,
      activeRoundId: null,
      pendingRippleFiles: [],
      fixedRecords: [],
      historyBySurfaceId: {},
    };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(p, 'utf8'));
  } catch (err) {
    throw new Error(
      `harden-loop 台账文件损坏 (${p}): ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (
    parsed === null ||
    typeof parsed !== 'object' ||
    typeof (parsed as HardenLedger).roundsExecuted !== 'number' ||
    !Array.isArray((parsed as HardenLedger).fixedRecords) ||
    typeof (parsed as HardenLedger).historyBySurfaceId !== 'object'
  ) {
    throw new Error(`harden-loop 台账结构异常 (${p})`);
  }
  const ledger = parsed as HardenLedger;
  if (maxRoundsOverride !== undefined) {
    return { ...ledger, maxRounds: maxRoundsOverride };
  }
  return ledger;
}

export function saveHardenLedger(ledger: HardenLedger): void {
  const p = getLedgerFilePath(ledger.repoRoot, ledger.targetRel);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, `${JSON.stringify(ledger, null, 2)}\n`, 'utf8');
}

export function loadRoundState(
  repoRoot: string,
  targetRel: string,
  roundId: string,
): RoundState {
  const p = getRoundFilePath(repoRoot, targetRel, roundId);
  if (!existsSync(p)) {
    throw new Error(`未找到轮次状态文件: ${roundId}`);
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(p, 'utf8'));
  } catch (err) {
    throw new Error(
      `轮次状态文件损坏 (${p}): ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (
    parsed === null ||
    typeof parsed !== 'object' ||
    typeof (parsed as RoundState).roundId !== 'string' ||
    !Array.isArray((parsed as RoundState).surfaces) ||
    !Array.isArray((parsed as RoundState).probes)
  ) {
    throw new Error(`轮次状态结构异常 (${p})`);
  }
  return parsed as RoundState;
}

export function saveRoundState(
  repoRoot: string,
  targetRel: string,
  round: RoundState,
): void {
  const p = getRoundFilePath(repoRoot, targetRel, round.roundId);
  mkdirSync(dirname(p), { recursive: true });
  writeFileSync(p, `${JSON.stringify(round, null, 2)}\n`, 'utf8');
}

/** 比对历史 DEFERRED/WONTFIX 条目与当前磁盘文件 SHA-256: 源码未变保持锁定, 源码变动自动解封为 reeligible */
export function partitionHistoricalSurfaces(
  repoRoot: string,
  ledger: HardenLedger,
  currentSurfaces?: readonly AttackSurface[],
): {
  lockedIds: Set<string>;
  locked: HistoricalSurfaceEntry[];
  reeligible: ReeligibleItem[];
} {
  const lockedIds = new Set<string>();
  const locked: HistoricalSurfaceEntry[] = [];
  const reeligible: ReeligibleItem[] = [];
  const currentIds =
    currentSurfaces !== undefined
      ? new Set(currentSurfaces.map((s) => s.id))
      : null;

  for (const entry of Object.values(ledger.historyBySurfaceId)) {
    const abs = join(repoRoot, entry.file);
    const curHash = sha256File(abs);
    if (curHash === entry.fileSha256AtDecision) {
      lockedIds.add(entry.surfaceId);
      locked.push(entry);
    } else if (currentIds === null || currentIds.has(entry.surfaceId)) {
      reeligible.push({
        surfaceId: entry.surfaceId,
        file: entry.file,
        category: entry.category,
        previousVerdict: entry.verdict,
        reason: entry.reason,
        reopenReason:
          curHash === 'missing'
            ? `关联文件已移除 (${entry.file})`
            : `关联文件哈希已变更 (${entry.fileSha256AtDecision.slice(0, 8)} -> ${curHash.slice(0, 8)})`,
      });
    }
  }

  locked.sort((a, b) => a.surfaceId.localeCompare(b.surfaceId));
  reeligible.sort((a, b) => a.surfaceId.localeCompare(b.surfaceId));
  return { lockedIds, locked, reeligible };
}

/** 根据磁盘台账与切片总数确定性裁决是否自然收敛或达轮次上限 */
export function evaluateStopping(
  ledger: HardenLedger,
  sliceCount: number,
): StoppingEvaluation {
  const requiredCleanStreak = Math.max(1, sliceCount);
  if (ledger.activeRoundId !== null) {
    return {
      decision: 'ACTIVE_ROUND',
      roundsExecuted: ledger.roundsExecuted,
      maxRounds: ledger.maxRounds,
      cleanStreak: ledger.cleanStreak,
      requiredCleanStreak,
      reason: `存在尚未结案的活跃轮次 ${ledger.activeRoundId}, 请先 evaluate / close-round / recover`,
    };
  }
  if (
    ledger.cleanStreak >= requiredCleanStreak &&
    ledger.roundsExecuted >= requiredCleanStreak
  ) {
    return {
      decision: 'CONVERGED',
      roundsExecuted: ledger.roundsExecuted,
      maxRounds: ledger.maxRounds,
      cleanStreak: ledger.cleanStreak,
      requiredCleanStreak,
      reason: `已完整轮转全部 ${requiredCleanStreak} 个切片且连续 ${ledger.cleanStreak} 轮经实跑对抗探针确认零高/中置信度新发现, 自然收敛`,
    };
  }
  if (ledger.roundsExecuted >= ledger.maxRounds) {
    return {
      decision: 'MAX_ROUNDS_REACHED',
      roundsExecuted: ledger.roundsExecuted,
      maxRounds: ledger.maxRounds,
      cleanStreak: ledger.cleanStreak,
      requiredCleanStreak,
      reason: `已达到最大轮次上限 (${ledger.maxRounds} 轮, 当前连续洁净轮次 ${ledger.cleanStreak}/${requiredCleanStreak})`,
    };
  }
  return {
    decision: 'CONTINUE',
    roundsExecuted: ledger.roundsExecuted,
    maxRounds: ledger.maxRounds,
    cleanStreak: ledger.cleanStreak,
    requiredCleanStreak,
    reason: `继续轮转加固 (已完成 ${ledger.roundsExecuted}/${ledger.maxRounds} 轮, 连续实证洁净 ${ledger.cleanStreak}/${requiredCleanStreak})`,
  };
}

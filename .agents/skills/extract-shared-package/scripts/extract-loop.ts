/**
 * extract-shared-package 主命令行编排入口 (单一权威 CLI 契约 + 事务校验 + 双向自均衡)。
 */
import { existsSync, statSync } from 'node:fs';
import { join } from 'node:path';

import { scanWorkspace } from './analyzer.ts';
import {
  assertInsideRepo,
  assertRoundCheckpointMatch,
  assertValidCliFlags,
  collectSignatureArgs,
  formatCliUsage as formatUsage,
  getFlag,
  hasFlag,
  inspectRoundStatus,
  maybeHandleHelp,
  parseStrictNonNegativeInt,
  resolveRepoRoot,
  saveLastScanToTmp,
  splitCsv,
  writeOut,
} from './cli-helpers.ts';
import { cmdVerifyReabsorb, cmdVerifyRound } from './cli-verify.ts';
import { buildConsolidationMemberDigests } from './consolidation.ts';
import { evaluateEssenceProposal } from './essence-gate.ts';
import { buildMemberDigests } from './fs-utils.ts';
import {
  beginRoundCheckpoint,
  loadCheckpoint,
  loadLedger,
  recordFileBackup,
  rollbackRoundCheckpoint,
  syncDegenerationWatches,
  upsertLedgerRecord,
} from './ledger.ts';
import { buildExtractSummary } from './summary.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

export { resolveRepoRoot };

function cmdScan(argv: readonly string[], repoRoot: string): void {
  const maxRounds = parseStrictNonNegativeInt(argv, '--max-rounds') ?? 10;
  const cooldownDays = parseStrictNonNegativeInt(
    argv,
    '--cooldown-days',
    'EXTRACT_COOLDOWN_DAYS',
  );
  const deadCooldownDays = parseStrictNonNegativeInt(
    argv,
    '--dead-cooldown-days',
    'EXTRACT_DEAD_COOLDOWN_DAYS',
  );

  const ledger = loadLedger(repoRoot);
  const report = scanWorkspace(repoRoot, ledger, maxRounds, {
    cooldownDays,
    deadCooldownDays,
  });
  const watchSync = syncDegenerationWatches(repoRoot, report.degeneratedLibs);
  const savedTo = saveLastScanToTmp(repoRoot, report);

  if (hasFlag(argv, '--full')) {
    writeOut({ savedTo, watchSync, report });
    return;
  }

  writeOut({
    savedTo,
    watchSync,
    scannedAt: report.scannedAt,
    stats: report.stats,
    graph: {
      packages: report.graph.packages,
      layerDomainCounts: report.graph.layerDomainCounts,
      existingViolations: report.graph.existingViolations,
    },
    nextAction: report.nextAction,
    convergence: report.convergence,
    degeneratedLibs: report.degeneratedLibs,
    consolidationCandidates: report.consolidationCandidates,
    migrationResidues: report.migrationResidues,
    topClusters: report.clusters.slice(0, 15),
    suppressedCount: report.suppressed.length,
  });
}

function cmdSummary(argv: readonly string[], repoRoot: string): void {
  const cooldownDays = parseStrictNonNegativeInt(
    argv,
    '--cooldown-days',
    'EXTRACT_COOLDOWN_DAYS',
  );
  const deadCooldownDays = parseStrictNonNegativeInt(
    argv,
    '--dead-cooldown-days',
    'EXTRACT_DEAD_COOLDOWN_DAYS',
  );
  const ledger = loadLedger(repoRoot);
  const report = scanWorkspace(repoRoot, ledger, 10, {
    cooldownDays,
    deadCooldownDays,
  });
  writeOut(buildExtractSummary(report, ledger));
}

function cmdCheckProposal(argv: readonly string[], repoRoot: string): void {
  const packageName = getFlag(argv, '--name')?.trim();
  const description = getFlag(argv, '--description')?.trim();
  const consumers = splitCsv(getFlag(argv, '--consumers'));
  const exportedSymbols = splitCsv(getFlag(argv, '--exports'));
  const internalDeps = splitCsv(getFlag(argv, '--internal-deps'));
  const apiSignatures = collectSignatureArgs(argv);

  if (
    !packageName ||
    !description ||
    consumers.length === 0 ||
    exportedSymbols.length === 0
  ) {
    process.stderr.write(`${formatUsage('check-proposal')}\n`);
    process.exit(2);
  }

  const graph = buildWorkspaceGraph(repoRoot);
  const res = evaluateEssenceProposal(graph, {
    packageName,
    description,
    consumers,
    exportedSymbols,
    targetKind: 'private-lib',
    internalDeps,
    apiSignatures,
  });
  writeOut(res);
  if (!res.passed) process.exit(1);
}

function cmdBeginRound(argv: readonly string[], repoRoot: string): void {
  const name = getFlag(argv, '--name')?.trim();
  const dir = getFlag(argv, '--dir')?.trim();
  const modeRaw = (getFlag(argv, '--mode') ?? 'extract').trim();
  if (
    modeRaw !== 'extract' &&
    modeRaw !== 'reabsorb' &&
    modeRaw !== 'residue' &&
    modeRaw !== 'consolidate'
  ) {
    process.stderr.write(
      `不支持的 --mode "${modeRaw}", 仅允许 extract | reabsorb | residue | consolidate\n`,
    );
    process.exit(2);
  }
  const intoPath = getFlag(argv, '--into')?.trim();
  const sources = splitCsv(getFlag(argv, '--sources'));
  if (intoPath !== undefined && intoPath !== '' && modeRaw !== 'reabsorb') {
    process.stderr.write(
      '参数冲突: --into 仅允许与 --mode reabsorb 搭配使用\n',
    );
    process.exit(2);
  }
  if (sources.length > 0 && modeRaw !== 'consolidate') {
    process.stderr.write(
      '参数冲突: --sources 仅允许与 --mode consolidate 搭配使用\n',
    );
    process.exit(2);
  }
  if (!name || !dir) {
    process.stderr.write(`${formatUsage('begin-round')}\n`);
    process.exit(2);
  }
  const safeDir = assertInsideRepo(repoRoot, dir, '--dir');
  const safeInto =
    intoPath !== undefined && intoPath !== ''
      ? assertInsideRepo(repoRoot, intoPath, '--into')
      : undefined;
  const safeSources = sources.map((s) =>
    assertInsideRepo(repoRoot, s, '--sources'),
  );

  const defaultTouches =
    modeRaw === 'residue'
      ? []
      : [
          'package.json',
          'bun.lock',
          'tsconfig.json',
          'packages/create-clis/scripts/template-manifest.ts',
          'README.md',
          'README.zh-CN.md',
          'docs/README.md',
        ].filter((f) => {
          const abs = join(repoRoot, f);
          return existsSync(abs) && statSync(abs).isFile();
        });

  const touches = [
    ...new Set([...defaultTouches, ...splitCsv(getFlag(argv, '--touch'))]),
  ];
  const cp = beginRoundCheckpoint(
    repoRoot,
    name,
    safeDir,
    touches,
    modeRaw,
    modeRaw === 'consolidate'
      ? { consolidateSources: safeSources }
      : { reabsorbInto: safeInto },
  );
  writeOut(cp);
}

function cmdBackupFile(argv: readonly string[], repoRoot: string): void {
  const roundId = getFlag(argv, '--round')?.trim();
  const file = getFlag(argv, '--file')?.trim();
  if (!roundId || !file) {
    process.stderr.write(`${formatUsage('backup-file')}\n`);
    process.exit(2);
  }
  const safeFile = assertInsideRepo(repoRoot, file, '--file');
  const cp = loadCheckpoint(repoRoot, roundId);
  recordFileBackup(cp, safeFile);
  writeOut({ ok: true, roundId, file: safeFile });
}

function cmdCommitRound(argv: readonly string[], repoRoot: string): void {
  const fingerprint = getFlag(argv, '--fingerprint')?.trim();
  const name = getFlag(argv, '--name')?.trim();
  const reason = getFlag(argv, '--reason')?.trim();
  const roundId = getFlag(argv, '--round')?.trim();
  const modeRaw = (getFlag(argv, '--mode') ?? 'extract').trim();
  if (!fingerprint || !name || !reason) {
    process.stderr.write(`${formatUsage('commit-round')}\n`);
    process.exit(2);
  }
  if (
    modeRaw !== 'extract' &&
    modeRaw !== 'reabsorb' &&
    modeRaw !== 'residue' &&
    modeRaw !== 'consolidate'
  ) {
    process.stderr.write(
      `不支持的 --mode "${modeRaw}", 仅允许 extract | reabsorb | residue | consolidate\n`,
    );
    process.exit(2);
  }

  const ledger = loadLedger(repoRoot);
  const closeId = roundId ?? ledger.activeRoundId;
  if (closeId !== undefined) {
    assertRoundCheckpointMatch(repoRoot, closeId, {
      expectedMode: modeRaw,
      expectedPkgName: name,
    });
  }

  const statusByMode = {
    extract: 'accepted',
    reabsorb: 'reabsorbed',
    residue: 'cleaned',
    consolidate: 'consolidated',
  } as const;
  const status = statusByMode[modeRaw];
  let memberDigests: Record<string, string> = {};
  let distinctDomains = 0;

  if (status === 'accepted') {
    const report = scanWorkspace(repoRoot, ledger);
    const match =
      report.clusters.find((c) => c.fingerprint === fingerprint) ??
      report.suppressed.find((c) => c.fingerprint === fingerprint) ??
      report.migrationResidues.find((c) => c.fingerprint === fingerprint);
    if (match !== undefined) {
      distinctDomains = match.distinctDomainCount;
      memberDigests = buildMemberDigests(match);
    }
  }

  const updated = upsertLedgerRecord(
    repoRoot,
    {
      fingerprint,
      status,
      packageName: name,
      reason,
      memberDigests,
      distinctDomains,
      recordedAt: new Date().toISOString(),
    },
    true,
    closeId,
  );
  writeOut({ ok: true, status, roundsExecuted: updated.roundsExecuted });
}

function cmdReject(argv: readonly string[], repoRoot: string): void {
  const fingerprint = getFlag(argv, '--fingerprint')?.trim();
  const reason = getFlag(argv, '--reason')?.trim();
  const statusRaw = (getFlag(argv, '--status') ?? 'rejected').trim();
  if (!fingerprint || !reason) {
    process.stderr.write(`${formatUsage('reject')}\n`);
    process.exit(2);
  }
  if (statusRaw !== 'rejected' && statusRaw !== 'deferred') {
    process.stderr.write(
      `不支持的 --status "${statusRaw}", 仅允许 rejected | deferred\n`,
    );
    process.exit(2);
  }

  // 必须现场实扫磁盘最新源码, 禁止复用可能过期的缓存以免写入陈旧 rawDigest
  const ledger = loadLedger(repoRoot);
  const report = scanWorkspace(repoRoot, ledger);

  const clusterMatch =
    report.clusters.find((c) => c.fingerprint === fingerprint) ??
    report.suppressed.find((c) => c.fingerprint === fingerprint) ??
    report.migrationResidues.find((c) => c.fingerprint === fingerprint);
  const degenMatch = report.degeneratedLibs.find(
    (d) => d.fingerprint === fingerprint,
  );
  const consMatch = report.consolidationCandidates.find(
    (c) => c.fingerprint === fingerprint,
  );

  if (
    clusterMatch === undefined &&
    degenMatch === undefined &&
    consMatch === undefined
  ) {
    process.stderr.write(
      `未在当前扫仓报告找到匹配指纹: ${fingerprint}, 拒绝写入空台账\n`,
    );
    process.exit(1);
  }

  let memberDigests: Record<string, string> = {};
  let distinctDomains = 0;
  let packageName: string | undefined;

  if (clusterMatch !== undefined) {
    distinctDomains = clusterMatch.distinctDomainCount;
    memberDigests = buildMemberDigests(clusterMatch);
  } else if (degenMatch !== undefined) {
    packageName = degenMatch.pkgName;
    distinctDomains = degenMatch.transitiveConsumerDomains.length;
    memberDigests[degenMatch.pkgName] =
      degenMatch.transitiveBusinessConsumers.join(',');
  } else if (consMatch !== undefined) {
    packageName = consMatch.members.map((m) => m.pkgName).join('+');
    distinctDomains = consMatch.members.length;
    memberDigests = buildConsolidationMemberDigests(consMatch);
  }

  const updated = upsertLedgerRecord(
    repoRoot,
    {
      fingerprint,
      status: statusRaw,
      packageName,
      reason,
      memberDigests,
      distinctDomains,
      recordedAt: new Date().toISOString(),
    },
    false,
  );
  writeOut({ ok: true, suppressedCount: updated.records.length });
}

function cmdRollbackRound(argv: readonly string[], repoRoot: string): void {
  const roundId = getFlag(argv, '--round')?.trim();
  if (!roundId) {
    process.stderr.write(`${formatUsage('rollback-round')}\n`);
    process.exit(2);
  }
  const res = rollbackRoundCheckpoint(repoRoot, roundId);
  writeOut({ ok: true, ...res });
}

function cmdRoundStatus(_argv: readonly string[], repoRoot: string): void {
  writeOut(inspectRoundStatus(repoRoot));
}

const COMMAND_HANDLERS: Record<
  string,
  (argv: readonly string[], repoRoot: string) => void
> = {
  scan: cmdScan,
  summary: cmdSummary,
  'check-proposal': cmdCheckProposal,
  'begin-round': cmdBeginRound,
  'backup-file': cmdBackupFile,
  'verify-round': cmdVerifyRound,
  'verify-reabsorb': cmdVerifyReabsorb,
  'commit-round': cmdCommitRound,
  reject: cmdReject,
  'rollback-round': cmdRollbackRound,
  'round-status': cmdRoundStatus,
};

function main(): void {
  try {
    const [cmd = '', ...rest] = process.argv.slice(2);
    if (maybeHandleHelp(cmd, rest)) return;
    assertValidCliFlags(cmd, rest);
    const repoRoot = resolveRepoRoot(rest);
    COMMAND_HANDLERS[cmd]!(rest, repoRoot);
  } catch (err) {
    process.stderr.write(
      `${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(1);
  }
}

if (import.meta.main) main();

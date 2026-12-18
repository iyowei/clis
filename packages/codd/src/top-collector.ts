/**
 * `codd top` 指标归约、差分速率计算、单应用连接预算对照与状态化采样器:
 * - 纯函数 `buildMongoTopSnapshot` / `buildMongoIndexAudit` 支持 100% 离线单测;
 * - 采样器 `createMongoTopSampler` 自动维护前后帧基线以计算实时 QPS、延迟与 WiredTiger 驱逐速率。
 */
import type { CoddLocale } from './locale.ts';
import { createMongoTopProbeRunner } from './top-probe.ts';
import { loadMongoTopTarget } from './top-target.ts';
import type {
  CollectMongoTopOptions,
  MongoAppBudgetStatus,
  MongoAppConnectionEntry,
  MongoDbIndexReport,
  MongoDeadIndexClass,
  MongoDeadIndexEntry,
  MongoIndexAuditSnapshot,
  MongoOpRatesMetrics,
  MongoTopRawIndexScan,
  MongoTopRawTick,
  MongoTopSampler,
  MongoTopSamplerOptions,
  MongoTopSnapshot,
  MongoTopTarget,
  MongoWiredTigerMetrics,
} from './top-types.ts';
import { buildMongoTopWarnings } from './top-warnings.ts';

const round1 = (v: number): number => Math.round(v * 10) / 10;
const round2 = (v: number): number => Math.round(v * 100) / 100;

const deltaRate = (
  curr: number,
  prev: number | undefined,
  dtSec: number,
): number => {
  if (prev === undefined || dtSec <= 0) return 0;
  const diff = curr - prev;
  if (diff <= 0) return 0;
  return round2(diff / dtSec);
};

const computeAvgLatencyMs = (
  curr: { latencyMicros: number; ops: number },
  prev?: { latencyMicros: number; ops: number },
): number => {
  if (prev !== undefined) {
    const dOps = curr.ops - prev.ops;
    const dLat = curr.latencyMicros - prev.latencyMicros;
    if (dOps > 0 && dLat >= 0) {
      return round2(dLat / dOps / 1000);
    }
    return 0;
  }
  if (curr.ops <= 0) return 0;
  return round2(curr.latencyMicros / curr.ops / 1000);
};

const computeIndexRatio = (indexBytes: number, dataBytes: number): number => {
  if (dataBytes <= 0) return 0;
  return round2(indexBytes / dataBytes);
};

const OBSERVE_INDEX_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;
const MIN_CANDIDATE_COLLECTION_DOCS = 100;

const classifyDeadIndex = (
  idx: MongoDeadIndexEntry,
  dbObjects: number,
  nowMs: number,
): MongoDeadIndexClass => {
  if (idx.unique || idx.ttl) return 'structural';
  if (
    dbObjects === 0 ||
    (idx.collectionObjects !== undefined &&
      idx.collectionObjects < MIN_CANDIDATE_COLLECTION_DOCS)
  ) {
    return 'fresh';
  }
  if (idx.since) {
    const sinceMs = Date.parse(idx.since);
    if (Number.isFinite(sinceMs) && nowMs - sinceMs < OBSERVE_INDEX_WINDOW_MS) {
      return 'fresh';
    }
  }
  return 'candidate';
};

const classSortRank = (cls: MongoDeadIndexClass | undefined): number => {
  if (cls === 'candidate') return 0;
  if (cls === 'fresh') return 1;
  return 2;
};

/** 将原始 `$indexStats` + `dbStats` 载荷归一化为带索引膨胀比与分级死索引清单的审计快照 */
export const buildMongoIndexAudit = (
  raw: MongoTopRawIndexScan,
  scannedAt: string,
  durationMs: number,
): MongoIndexAuditSnapshot => {
  const nowMs = Date.parse(scannedAt) || Date.now();
  let totalIndexes = 0;
  let totalDeadIndexes = 0;
  let actionableDeadIndexes = 0;
  let structuralZeroHitIndexes = 0;
  let freshZeroHitIndexes = 0;
  let totalDataBytes = 0;
  let totalIndexBytes = 0;

  const databases: MongoDbIndexReport[] = raw.databases.map((d) => {
    const ratio = computeIndexRatio(d.indexSizeBytes, d.dataSizeBytes);
    totalIndexes += d.indexesTotal;
    totalDeadIndexes += d.deadIndexes.length;
    totalDataBytes += d.dataSizeBytes;
    totalIndexBytes += d.indexSizeBytes;
    let dbActionable = 0;
    const classified = d.deadIndexes.map((idx) => {
      const classification = classifyDeadIndex(idx, d.objects, nowMs);
      if (classification === 'candidate') {
        dbActionable += 1;
        actionableDeadIndexes += 1;
      } else if (classification === 'structural') {
        structuralZeroHitIndexes += 1;
      } else {
        freshZeroHitIndexes += 1;
      }
      return { ...idx, classification };
    });
    const sortedDead = classified.sort(
      (a, b) =>
        classSortRank(a.classification) - classSortRank(b.classification) ||
        (b.sizeBytes ?? 0) - (a.sizeBytes ?? 0),
    );
    return {
      db: d.db,
      collections: d.collections,
      objects: d.objects,
      dataSizeBytes: d.dataSizeBytes,
      storageSizeBytes: d.storageSizeBytes,
      indexSizeBytes: d.indexSizeBytes,
      indexToDataRatio: ratio,
      indexesTotal: d.indexesTotal,
      deadIndexCount: sortedDead.length,
      actionableDeadIndexCount: dbActionable,
      deadIndexes: sortedDead,
    };
  });

  databases.sort(
    (a, b) =>
      b.actionableDeadIndexCount - a.actionableDeadIndexCount ||
      b.deadIndexCount - a.deadIndexCount ||
      b.indexSizeBytes - a.indexSizeBytes,
  );

  const overallRatio = computeIndexRatio(totalIndexBytes, totalDataBytes);

  return {
    scannedAt,
    durationMs,
    totalDatabases: databases.length,
    totalIndexes,
    totalDeadIndexes,
    actionableDeadIndexes,
    structuralZeroHitIndexes,
    freshZeroHitIndexes,
    totalDataBytes,
    totalIndexBytes,
    overallIndexToDataRatio: overallRatio,
    databases,
  };
};

const buildWiredTigerMetrics = (
  raw: MongoTopRawTick,
  prev: MongoTopRawTick | undefined,
  dtSec: number,
): MongoWiredTigerMetrics => {
  const wt = raw.wiredTiger;
  const pwt = prev?.wiredTiger;
  const usedPct =
    wt.maxBytes > 0 ? round1((wt.usedBytes / wt.maxBytes) * 100) : 0;
  const dirtyPct =
    wt.maxBytes > 0 ? round2((wt.dirtyBytes / wt.maxBytes) * 100) : 0;
  return {
    usedBytes: wt.usedBytes,
    maxBytes: wt.maxBytes,
    usedPct,
    dirtyBytes: wt.dirtyBytes,
    dirtyPct,
    modifiedEvictedTotal: wt.modifiedEvicted,
    unmodifiedEvictedTotal: wt.unmodifiedEvicted,
    appThreadEvictedTotal: wt.appThreadEvicted,
    modifiedEvictedPerSec: deltaRate(
      wt.modifiedEvicted,
      pwt?.modifiedEvicted,
      dtSec,
    ),
    unmodifiedEvictedPerSec: deltaRate(
      wt.unmodifiedEvicted,
      pwt?.unmodifiedEvicted,
      dtSec,
    ),
    appThreadEvictedPerSec: deltaRate(
      wt.appThreadEvicted,
      pwt?.appThreadEvicted,
      dtSec,
    ),
    pagesReadPerSec: deltaRate(wt.pagesRead, pwt?.pagesRead, dtSec),
    pagesWrittenPerSec: deltaRate(wt.pagesWritten, pwt?.pagesWritten, dtSec),
  };
};

const buildOpRatesMetrics = (
  raw: MongoTopRawTick,
  prev: MongoTopRawTick | undefined,
  dtSec: number,
): MongoOpRatesMetrics => {
  const isDelta = prev !== undefined && dtSec > 0;
  const oc = raw.opcounters;
  const poc = prev?.opcounters;
  const insertPerSec = deltaRate(oc.insert, poc?.insert, dtSec);
  const queryPerSec = deltaRate(oc.query, poc?.query, dtSec);
  const updatePerSec = deltaRate(oc.update, poc?.update, dtSec);
  const deletePerSec = deltaRate(oc.delete, poc?.delete, dtSec);
  const getmorePerSec = deltaRate(oc.getmore, poc?.getmore, dtSec);
  const commandPerSec = deltaRate(oc.command, poc?.command, dtSec);
  const totalPerSec = round2(
    insertPerSec +
      queryPerSec +
      updatePerSec +
      deletePerSec +
      getmorePerSec +
      commandPerSec,
  );
  return {
    insertPerSec,
    queryPerSec,
    updatePerSec,
    deletePerSec,
    getmorePerSec,
    commandPerSec,
    totalPerSec,
    readLatencyMs: computeAvgLatencyMs(
      raw.opLatencies.reads,
      prev?.opLatencies.reads,
    ),
    writeLatencyMs: computeAvgLatencyMs(
      raw.opLatencies.writes,
      prev?.opLatencies.writes,
    ),
    commandLatencyMs: computeAvgLatencyMs(
      raw.opLatencies.commands,
      prev?.opLatencies.commands,
    ),
    isDelta,
  };
};

const buildAppEntries = (
  raw: MongoTopRawTick,
  target: MongoTopTarget,
): MongoAppConnectionEntry[] => {
  const budget = target.appPoolBudget;
  const maxSockets = budget
    ? budget.recommendedMaxPoolSize + budget.sdamConnectionsPerApp
    : undefined;
  const entries: MongoAppConnectionEntry[] = raw.apps.map((a) => {
    const isUnnamed = a.appName === '<unnamed>' || a.appName.trim() === '';
    const isSelfProbe = a.appName === 'codd-top';
    let budgetStatus: MongoAppBudgetStatus = 'unknown';
    let budgetUsedPct: number | undefined;
    if (maxSockets !== undefined && maxSockets > 0 && !isSelfProbe) {
      budgetUsedPct = round1((a.total / maxSockets) * 100);
      if (a.total > maxSockets) budgetStatus = 'over';
      else if (budgetUsedPct >= 80) budgetStatus = 'warn';
      else budgetStatus = 'ok';
    }
    return {
      appName: a.appName,
      isUnnamed,
      isSelfProbe,
      total: a.total,
      active: a.active,
      idle: a.idle,
      users: [...a.users],
      ...(budget !== undefined && !isSelfProbe
        ? {
            budgetMaxPoolSize: budget.recommendedMaxPoolSize,
            budgetMaxSockets: maxSockets,
            budgetUsedPct,
          }
        : {}),
      budgetStatus,
    };
  });
  entries.sort((a, b) => {
    if (a.isSelfProbe !== b.isSelfProbe) return a.isSelfProbe ? 1 : -1;
    return b.total - a.total || a.appName.localeCompare(b.appName);
  });
  return entries;
};

/** 纯函数: 将原始探针结果与上一帧基线归约为 `MongoTopSnapshot` */
export const buildMongoTopSnapshot = (input: {
  target: MongoTopTarget;
  rawTick: MongoTopRawTick;
  prevRawTick?: MongoTopRawTick;
  prevTimestampMs?: number;
  nowMs: number;
  durationMs: number;
  indexAudit?: MongoIndexAuditSnapshot;
  locale?: CoddLocale;
}): MongoTopSnapshot => {
  const { target, rawTick, prevRawTick, prevTimestampMs, nowMs, durationMs } =
    input;
  const dtSec =
    prevTimestampMs !== undefined && nowMs > prevTimestampMs
      ? (nowMs - prevTimestampMs) / 1000
      : 0;
  const totalConns =
    rawTick.connections.current + rawTick.connections.available;
  const connUsedPct =
    totalConns > 0
      ? round1((rawTick.connections.current / totalConns) * 100)
      : 0;
  const oplogUsedPct =
    rawTick.oplog.maxBytes > 0
      ? round1((rawTick.oplog.usedBytes / rawTick.oplog.maxBytes) * 100)
      : 0;
  const budget = target.appPoolBudget;
  const base: Omit<MongoTopSnapshot, 'warnings'> = {
    collectedAt: new Date(nowMs).toISOString(),
    durationMs,
    target: {
      deployId: target.deployId,
      name: target.name,
      hostLabel: target.hostLabel,
      port: target.port,
      mode: target.mode,
      ...(target.fingerprint ? { fingerprint: target.fingerprint } : {}),
    },
    server: {
      version: rawTick.version,
      host: rawTick.host,
      uptimeSec: rawTick.uptimeSec,
      pid: rawTick.pid,
      ...(rawTick.rsName ? { rsName: rawTick.rsName } : {}),
      role: rawTick.role,
    },
    connections: {
      current: rawTick.connections.current,
      available: rawTick.connections.available,
      total: totalConns,
      usedPct: connUsedPct,
      active: rawTick.connections.active,
      totalCreated: rawTick.connections.totalCreated,
    },
    wiredTiger: buildWiredTigerMetrics(rawTick, prevRawTick, dtSec),
    tickets: rawTick.tickets,
    oplog: {
      available: rawTick.oplog.available,
      ...(rawTick.rsName ? { rsName: rawTick.rsName } : {}),
      role: rawTick.role,
      usedBytes: rawTick.oplog.usedBytes,
      maxBytes: rawTick.oplog.maxBytes,
      usedPct: oplogUsedPct,
      windowSeconds: rawTick.oplog.windowSeconds,
      ...(rawTick.oplog.firstTs ? { firstTs: rawTick.oplog.firstTs } : {}),
      ...(rawTick.oplog.lastTs ? { lastTs: rawTick.oplog.lastTs } : {}),
    },
    ops: buildOpRatesMetrics(rawTick, prevRawTick, dtSec),
    ...(budget !== undefined
      ? {
          appBudget: {
            maxIncomingConnections: budget.maxIncomingConnections,
            appCount: budget.appCount,
            reservedSystemConnections: budget.reservedSystemConnections,
            sdamConnectionsPerApp: budget.sdamConnectionsPerApp,
            recommendedMaxPoolSize: budget.recommendedMaxPoolSize,
            maxSocketsPerApp:
              budget.recommendedMaxPoolSize + budget.sdamConnectionsPerApp,
          },
        }
      : {}),
    apps: buildAppEntries(rawTick, target),
    slowOps: rawTick.slowOps,
    ...(input.indexAudit ? { indexAudit: input.indexAudit } : {}),
  };

  return {
    ...base,
    warnings: buildMongoTopWarnings({ snapshot: base, locale: input.locale }),
  };
};

/** 创建带 SSH 连接复用与前后帧差分基线的 MongoDB 采样器 */
export const createMongoTopSampler = (
  target: MongoTopTarget,
  opts?: MongoTopSamplerOptions,
): MongoTopSampler => {
  const timeoutMs = opts?.timeoutMs ?? 12_000;
  const indexTimeoutMs = opts?.indexTimeoutMs ?? 30_000;
  const runner =
    opts?.executeTick && opts?.executeIndexScan
      ? null
      : createMongoTopProbeRunner(target, opts?.locale);

  let prevRaw: MongoTopRawTick | undefined;
  let prevMs: number | undefined;
  let lastIndexAudit: MongoIndexAuditSnapshot | undefined;

  const scanIndexes = async (
    signal?: AbortSignal,
  ): Promise<MongoIndexAuditSnapshot> => {
    const start = Date.now();
    const raw = opts?.executeIndexScan
      ? await opts.executeIndexScan(signal)
      : await runner!.runIndexScan(indexTimeoutMs, signal);
    const now = Date.now();
    lastIndexAudit = buildMongoIndexAudit(
      raw,
      new Date(now).toISOString(),
      now - start,
    );
    return lastIndexAudit;
  };

  return {
    target,
    async sample(sampleOpts) {
      const start = Date.now();
      const rawTick = opts?.executeTick
        ? await opts.executeTick(sampleOpts?.signal)
        : await runner!.runTick(timeoutMs, sampleOpts?.signal);
      const tickEnd = Date.now();
      if (sampleOpts?.includeIndexes) {
        await scanIndexes(sampleOpts.signal);
      }
      const snapshot = buildMongoTopSnapshot({
        target,
        rawTick,
        prevRawTick: prevRaw,
        prevTimestampMs: prevMs,
        nowMs: tickEnd,
        durationMs: tickEnd - start,
        indexAudit: lastIndexAudit,
        locale: opts?.locale,
      });
      prevRaw = rawTick;
      prevMs = tickEnd;
      return snapshot;
    },
    scanIndexes,
    async close() {
      if (runner) await runner.close();
    },
  };
};

/** 一次性采集 MongoDB 运行快照 (自动管理 SSH 连接与回收) */
export const collectMongoTopSnapshot = async (
  opts: CollectMongoTopOptions,
): Promise<MongoTopSnapshot> => {
  const target = loadMongoTopTarget(opts);
  const sampler = createMongoTopSampler(target, {
    locale: opts.locale,
    timeoutMs: opts.timeoutMs,
    indexTimeoutMs: opts.indexTimeoutMs,
  });
  try {
    return await sampler.sample({
      includeIndexes: opts.includeIndexes,
      signal: opts.signal,
    });
  } finally {
    await sampler.close();
  }
};

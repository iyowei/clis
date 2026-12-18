/**
 * `codd top` 状态化采样器: 前后帧差分基线、索引审计后台异步刷新 (`scanIndexes` 不阻塞主 tick)
 * 与一次性快照采集 (`collectMongoTopSnapshot` 阻塞等待索引审计)。
 */
import {
  buildMongoIndexAudit,
  buildMongoTopSnapshot,
} from './top-collector.ts';
import { createMongoTopProbeRunner } from './top-probe.ts';
import { loadMongoTopTarget } from './top-target.ts';
import type {
  CollectMongoTopOptions,
  MongoIndexAuditSnapshot,
  MongoTopRawTick,
  MongoTopSampler,
  MongoTopSamplerOptions,
  MongoTopSnapshot,
  MongoTopTarget,
} from './top-types.ts';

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
  let inflightIndex: Promise<MongoIndexAuditSnapshot | undefined> | undefined;
  let closed = false;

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
    if (!closed) opts?.onIndexAuditUpdated?.(lastIndexAudit);
    return lastIndexAudit;
  };

  const triggerBackgroundIndex = (
    signal?: AbortSignal,
  ): Promise<MongoIndexAuditSnapshot | undefined> => {
    if (inflightIndex) return inflightIndex;
    const task = scanIndexes(signal)
      .catch((err: unknown) => {
        if (!closed) opts?.onIndexAuditError?.(err);
        return lastIndexAudit;
      })
      .finally(() => {
        if (inflightIndex === task) inflightIndex = undefined;
      });
    inflightIndex = task;
    return task;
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
        if (sampleOpts.awaitIndexes === true) {
          await scanIndexes(sampleOpts.signal);
        } else {
          // 后台异步刷新: 不阻塞当前 tick 刷新节奏, 完成后通过回调驱动重绘
          void triggerBackgroundIndex(sampleOpts.signal);
        }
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
      closed = true;
      if (inflightIndex) await inflightIndex.catch(() => undefined);
      inflightIndex = undefined;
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
      awaitIndexes: true,
      signal: opts.signal,
    });
  } finally {
    await sampler.close();
  }
};

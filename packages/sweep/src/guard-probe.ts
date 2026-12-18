/**
 * 安全闸单目标原始形态探针 (内部模块, 供 `guard.ts` 的 validateTargets 阶段 A 消费):
 * 并发 lstat (不跟进末段) 记录原始实体形态 + realpath 归一, 用于 general 模式实体形态复核与跨叶名重定向防线。
 */
import { lstat, realpath } from 'node:fs/promises';

import { SweepError } from './errors.ts';
import { guardCancelMessage } from './guard-device.ts';
import type { SweepLocale } from './locale.ts';

/** 安全闸与设备探针只读元数据并发上限 */
export const GUARD_CONCURRENCY = 32;

/** 有界并发按索引映射, 派发前检查取消信号, 保持输出与输入下标严格对齐 */
export async function mapConcurrent<T, R>(
  items: readonly T[],
  limit: number,
  fn: (item: T, index: number) => Promise<R>,
  signal?: AbortSignal,
  locale?: SweepLocale,
): Promise<R[]> {
  const out: R[] = Array.from({ length: items.length });
  if (items.length === 0) return out;
  let next = 0;
  let cancelled = false;
  const workerCount = Math.min(limit, items.length);
  await Promise.all(
    Array.from({ length: workerCount }, async () => {
      while (!cancelled) {
        if (signal?.aborted) {
          cancelled = true;
          return;
        }
        const idx = next;
        if (idx >= items.length) return;
        next += 1;
        out[idx] = await fn(items[idx]!, idx);
      }
    }),
  );
  if (cancelled || signal?.aborted) {
    throw new SweepError('CANCELLED', guardCancelMessage(locale), {
      phase: 'validate',
    });
  }
  return out;
}

export type OriginalEntityKind = 'dir' | 'file' | 'other';

export interface TargetEntityProbe {
  real: string | null;
  originalKind: OriginalEntityKind | null;
  errno: string | undefined;
}

export type TargetProbeResult =
  { leafInvalid: true } | (TargetEntityProbe & { leafInvalid: false });

export interface GeneralTargetCheck {
  originalKind: OriginalEntityKind | null;
  expectedKind: 'file' | 'dir' | undefined;
  realLeaf: string;
  targetLeaf: string;
  fold: (value: string) => string;
}

/** 泛化模式目标复核: 拒绝原始软链/特殊实体、实体类型与计划不符、realpath 跨叶名重定向 */
export function generalTargetViolation(
  check: GeneralTargetCheck,
): 'entity' | 'leaf' | null {
  const entityInvalid =
    check.originalKind === null ||
    check.originalKind === 'other' ||
    (check.expectedKind !== undefined &&
      check.expectedKind !== check.originalKind);
  if (entityInvalid) return 'entity';
  return check.fold(check.realLeaf) !== check.fold(check.targetLeaf)
    ? 'leaf'
    : null;
}

/** 探测单个目标的原始 lstat 形态与 realpath (lstat 失败即短路, 保留 errno 供上层分类) */
export async function probeTargetEntity(
  target: string,
): Promise<TargetEntityProbe> {
  let originalKind: OriginalEntityKind = 'other';
  try {
    const stats = await lstat(target);
    if (stats.isDirectory()) originalKind = 'dir';
    else if (stats.isFile()) originalKind = 'file';
  } catch (error) {
    return {
      real: null,
      originalKind: null,
      errno: (error as { code?: string }).code,
    };
  }
  try {
    return { real: await realpath(target), originalKind, errno: undefined };
  } catch (error) {
    return {
      real: null,
      originalKind,
      errno: (error as { code?: string }).code,
    };
  }
}

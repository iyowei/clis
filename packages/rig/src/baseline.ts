/**
 * 跨版本基线水位线持久化与回归差分 (`~/.cache/rig/<repoHash>/history.jsonl`)。
 */
import { createHash } from 'node:crypto';
import { appendFileSync, existsSync, mkdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

import type { RigBaselineDiff, RigBaselineEntry, RigReport } from './types.ts';

function resolveDefaultCacheRoot(): string {
  const xdg = (process.env.XDG_CACHE_HOME ?? '').trim();
  if (xdg !== '') return join(xdg, 'rig');
  const envHome = (process.env.HOME ?? '').trim();
  const envProfile = (process.env.USERPROFILE ?? '').trim();
  const baseHome = envHome || envProfile || homedir();
  return join(baseHome, '.cache', 'rig');
}

export function resolveBaselineFile(
  targetDir: string,
  cacheDir?: string,
): string {
  const root = cacheDir ?? resolveDefaultCacheRoot();
  const hash = createHash('sha256')
    .update(resolve(targetDir))
    .digest('hex')
    .slice(0, 16);
  return join(root, hash, 'history.jsonl');
}

export function readBaselineHistory(
  targetDir: string,
  cacheDir?: string,
): RigBaselineEntry[] {
  const filePath = resolveBaselineFile(targetDir, cacheDir);
  if (!existsSync(filePath)) return [];
  const entries: RigBaselineEntry[] = [];
  const raw = readFileSync(filePath, 'utf8');
  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      const parsed = JSON.parse(trimmed) as RigBaselineEntry;
      if (parsed && parsed.schemaVersion === 1) entries.push(parsed);
    } catch {
      // 跳过损坏行以防阻塞新基线读取
    }
  }
  return entries;
}

export function toBaselineEntry(report: RigReport): RigBaselineEntry {
  return {
    schemaVersion: 1,
    timestamp: report.timestamp,
    gitCommit: report.gitCommit,
    passed: report.passed,
    strict: report.strict,
    executedCount: report.verdict.executedCount,
    failedRuleIds: [
      ...new Set(report.verdict.failures.map((f) => f.id)),
    ].sort(),
    warnedRuleIds: [
      ...new Set(report.verdict.warnings.map((w) => w.id)),
    ].sort(),
    waivedRuleIds: [...new Set(report.verdict.waived.map((w) => w.id))].sort(),
    stacks: [...report.detectedStacks],
  };
}

export function appendBaselineEntry(
  targetDir: string,
  entry: RigBaselineEntry,
  cacheDir?: string,
): string {
  const filePath = resolveBaselineFile(targetDir, cacheDir);
  mkdirSync(resolve(filePath, '..'), { recursive: true });
  appendFileSync(filePath, `${JSON.stringify(entry)}\n`, 'utf8');
  return filePath;
}

export function computeRigBaselineDiff(
  previous: RigBaselineEntry,
  current: RigBaselineEntry,
): RigBaselineDiff {
  const prevFailed = new Set(previous.failedRuleIds);
  const currFailed = new Set(current.failedRuleIds);
  const prevWarned = new Set(previous.warnedRuleIds);

  const newlyFailed = current.failedRuleIds.filter((id) => !prevFailed.has(id));
  const fixed = previous.failedRuleIds.filter((id) => !currFailed.has(id));
  const newlyWarned = current.warnedRuleIds.filter(
    (id) => !prevWarned.has(id) && !prevFailed.has(id),
  );

  return {
    previousTimestamp: previous.timestamp,
    previousCommit: previous.gitCommit,
    currentCommit: current.gitCommit,
    newlyFailed,
    fixed,
    newlyWarned,
    regressed: newlyFailed.length > 0,
  };
}

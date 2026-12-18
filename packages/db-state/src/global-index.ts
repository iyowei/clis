/**
 * 全局非敏感 `index.json` 排他读写、`ls` 全局聚合查询、裸名回退查找与跨工具冲突采集。
 */
import { existsSync } from 'node:fs';
import { basename, dirname } from 'node:path';

import {
  type ConflictCandidateEntry,
  type EndpointConflict,
  type EndpointSummary,
  detectEndpointConflicts,
} from './conflicts.ts';
import {
  assertSafeStateFile,
  ensureSafeDir,
  readRegularTextFile,
  withFileLock,
  writeFileAtomic,
} from './fs-guard.ts';
import { assertNoSensitiveKeys } from './sensitive-guard.ts';
import { peerToolOf, resolveGlobalIndexPath } from './state-dirs.ts';
import {
  DbStateError,
  type DbStateLocale,
  type DbToolId,
  dbLoc,
} from './types.ts';

export {
  type ConflictCandidateEntry,
  type EndpointConflict,
  type EndpointKind,
  type EndpointSummary,
  buildEndpointsFromTargets,
  detectEndpointConflicts,
  extractSshHost,
  formatEndpointConflictWarning,
  normalizeHostKey,
} from './conflicts.ts';
export {
  type ResolveStateDirOptions,
  resolveGlobalDataDir,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
} from './state-dirs.ts';

export type GlobalStorageKind = 'local-lock' | 'global-only';
export type InstanceHealthStatus =
  'active' | 'manifest-missing' | 'lock-missing' | 'global-only';

export interface GlobalIndexEntry {
  fingerprint: string;
  tool: DbToolId;
  name: string;
  mode: string;
  storage: GlobalStorageKind;
  manifestPath: string | null;
  lockPath: string;
  endpoints: EndpointSummary[];
  updatedAt: string;
}

export interface GlobalIndexV1 {
  schemaVersion: 1;
  tool: DbToolId;
  updatedAt: string;
  entries: Record<string, GlobalIndexEntry>;
}

export interface QueriedInstance {
  entry: GlobalIndexEntry;
  status: InstanceHealthStatus;
  lockExists: boolean;
  manifestExists: boolean;
}

export interface GlobalConflictReport extends EndpointConflict {
  sourceTool: DbToolId;
  sourceName: string;
  sourceFingerprint: string;
  sourceManifestPath: string | null;
}

export interface GlobalInstancesQueryResult {
  stateDir: string;
  indexFile: string;
  instances: QueriedInstance[];
  conflicts: GlobalConflictReport[];
}

export type BareManifestLookupResult =
  | { kind: 'found'; manifestPath: string; entry: GlobalIndexEntry }
  | { kind: 'ambiguous'; candidates: GlobalIndexEntry[] }
  | { kind: 'none' };

const emptyIndex = (tool: DbToolId): GlobalIndexV1 => ({
  schemaVersion: 1,
  tool,
  updatedAt: new Date(0).toISOString(),
  entries: {},
});

const FORBIDDEN_INDEX_KEYS = new Set(['__proto__', 'constructor', 'prototype']);
const isIndexPlainObj = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v);
const isIndexEntryValid = (v: unknown): v is GlobalIndexEntry => {
  if (!isIndexPlainObj(v)) return false;
  return (
    typeof v.fingerprint === 'string' &&
    (v.tool === 'codd' || v.tool === 'redd') &&
    typeof v.name === 'string' &&
    typeof v.mode === 'string' &&
    (v.storage === 'local-lock' || v.storage === 'global-only') &&
    (v.manifestPath === null || typeof v.manifestPath === 'string') &&
    typeof v.lockPath === 'string' &&
    Array.isArray(v.endpoints) &&
    v.endpoints.every((ep) => isIndexPlainObj(ep)) &&
    typeof v.updatedAt === 'string'
  );
};

const isValidIndexShape = (
  raw: unknown,
  tool: DbToolId,
): raw is GlobalIndexV1 => {
  if (!isIndexPlainObj(raw)) {
    return false;
  }
  const obj = raw as Record<string, unknown>;
  if (
    obj.schemaVersion !== 1 ||
    obj.tool !== tool ||
    !isIndexPlainObj(obj.entries)
  ) {
    return false;
  }
  for (const [key, entry] of Object.entries(
    obj.entries as Record<string, unknown>,
  )) {
    if (FORBIDDEN_INDEX_KEYS.has(key) || !isIndexEntryValid(entry)) {
      return false;
    }
  }
  return true;
};

/** 只读加载全局索引 (不存在返回空索引; 损坏或含敏感字段抛 DbStateError) */
export function readGlobalIndex(
  indexFile: string,
  tool: DbToolId,
  locale?: DbStateLocale,
): GlobalIndexV1 {
  assertSafeStateFile(indexFile, locale);
  if (!existsSync(indexFile)) return emptyIndex(tool);
  const rawText = readRegularTextFile(indexFile, { locale });
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new DbStateError(
      dbLoc(
        locale,
        `全局索引文件 ${indexFile} 损坏 (不是合法 JSON): ${detail}`,
        `Corrupted global index ${indexFile} (invalid JSON): ${detail}`,
      ),
    );
  }
  assertNoSensitiveKeys(parsed, indexFile, { locale });
  if (!isValidIndexShape(parsed, tool)) {
    throw new DbStateError(
      dbLoc(
        locale,
        `全局索引文件 ${indexFile} 结构非法, 已拒绝加载`,
        `Invalid global index schema at ${indexFile}; refused to load`,
      ),
    );
  }
  return parsed;
}

/** 在 `index.json.lock` 排他锁内原子 upsert 单条实例记录 (物理无敏红线守卫 + 0644 落盘) */
export function upsertGlobalIndexEntry(
  indexFile: string,
  tool: DbToolId,
  entry: GlobalIndexEntry,
  locale?: DbStateLocale,
): GlobalIndexV1 {
  assertNoSensitiveKeys(entry, indexFile, { locale });
  ensureSafeDir(dirname(indexFile), 0o755, locale, true);
  return withFileLock(
    indexFile,
    () => {
      const current = readGlobalIndex(indexFile, tool, locale);
      if (FORBIDDEN_INDEX_KEYS.has(entry.fingerprint)) {
        throw new DbStateError(
          dbLoc(
            locale,
            `拒绝非法的全局索引条目键名: ${entry.fingerprint}`,
            `Refusing unsafe global index entry key: ${entry.fingerprint}`,
          ),
        );
      }
      const nextEntries: Record<string, GlobalIndexEntry> = {};
      const keys = Object.keys(current.entries)
        .filter((k) => k !== entry.fingerprint)
        .concat(entry.fingerprint)
        .sort();
      for (const key of keys) {
        nextEntries[key] =
          key === entry.fingerprint ? entry : current.entries[key]!;
      }
      const next: GlobalIndexV1 = {
        schemaVersion: 1,
        tool,
        updatedAt: entry.updatedAt,
        entries: nextEntries,
      };
      assertNoSensitiveKeys(next, indexFile, { locale });
      writeFileAtomic(
        indexFile,
        `${JSON.stringify(next, null, 2)}\n`,
        0o644,
        locale,
      );
      return next;
    },
    { toolName: tool, locale },
  );
}

/** 只读采集本工具与同级对端工具的活跃端点候选集 (供冲突检测使用) */
export function collectActiveConflictCandidates(opts: {
  tool: DbToolId;
  stateDir: string;
  peerStateDir?: string | null;
  locale?: DbStateLocale;
}): ConflictCandidateEntry[] {
  const out: ConflictCandidateEntry[] = [];
  const loadFrom = (
    dir: string,
    tool: DbToolId,
    ignoreErrors: boolean,
  ): void => {
    const idxFile = resolveGlobalIndexPath(dir);
    if (!existsSync(idxFile)) return;
    try {
      const idx = readGlobalIndex(idxFile, tool, opts.locale);
      for (const entry of Object.values(idx.entries)) {
        if (!existsSync(entry.lockPath)) continue;
        out.push({
          fingerprint: entry.fingerprint,
          tool: entry.tool,
          name: entry.name,
          manifestPath: entry.manifestPath,
          endpoints: entry.endpoints,
        });
      }
    } catch (err) {
      if (!ignoreErrors) throw err;
    }
  };
  loadFrom(opts.stateDir, opts.tool, false);
  if (opts.peerStateDir) {
    loadFrom(opts.peerStateDir, peerToolOf(opts.tool), true);
  }
  return out;
}

/** 查询全局索引并实时核对磁盘锁与清单在位状态 + 跨实例/跨工具端口冲突 */
export function queryGlobalInstances(opts: {
  tool: DbToolId;
  stateDir: string;
  peerStateDir?: string | null;
  locale?: DbStateLocale;
}): GlobalInstancesQueryResult {
  const indexFile = resolveGlobalIndexPath(opts.stateDir);
  const index = readGlobalIndex(indexFile, opts.tool, opts.locale);
  const instances: QueriedInstance[] = [];

  for (const entry of Object.values(index.entries).sort(
    (a, b) =>
      a.name.localeCompare(b.name) ||
      a.fingerprint.localeCompare(b.fingerprint),
  )) {
    const lockExists = existsSync(entry.lockPath);
    const manifestExists =
      entry.manifestPath !== null && existsSync(entry.manifestPath);
    let status: InstanceHealthStatus;
    if (!lockExists) {
      status = 'lock-missing';
    } else if (entry.storage === 'global-only') {
      status = 'global-only';
    } else if (entry.manifestPath !== null && !manifestExists) {
      status = 'manifest-missing';
    } else {
      status = 'active';
    }
    instances.push({ entry, status, lockExists, manifestExists });
  }

  const activeCandidates = collectActiveConflictCandidates(opts);
  const conflicts: GlobalConflictReport[] = [];
  const seenPairs = new Set<string>();

  for (const item of instances) {
    if (!item.lockExists) continue;
    const hits = detectEndpointConflicts({
      currentTool: opts.tool,
      currentFingerprint: item.entry.fingerprint,
      currentEndpoints: item.entry.endpoints,
      candidates: activeCandidates,
    });
    for (const hit of hits) {
      const pairIds = [
        `${opts.tool}:${item.entry.fingerprint}`,
        `${hit.otherTool}:${hit.otherFingerprint}`,
      ].sort();
      const dedupeKey = `${pairIds[0]}|${pairIds[1]}|${hit.hostKey}|${hit.port}|${hit.kind}`;
      if (seenPairs.has(dedupeKey)) continue;
      seenPairs.add(dedupeKey);
      conflicts.push({
        ...hit,
        sourceTool: opts.tool,
        sourceName: item.entry.name,
        sourceFingerprint: item.entry.fingerprint,
        sourceManifestPath: item.entry.manifestPath,
      });
    }
  }

  return { stateDir: opts.stateDir, indexFile, instances, conflicts };
}

/** 按裸名从全局索引回退匹配已登记且仍在磁盘上的清单路径 */
export function findManifestInGlobalIndex(
  indexFile: string,
  tool: DbToolId,
  query: string,
  locale?: DbStateLocale,
): BareManifestLookupResult {
  if (!existsSync(indexFile)) return { kind: 'none' };
  const idx = readGlobalIndex(indexFile, tool, locale);
  const qLower = query.trim().toLowerCase();
  const qWithJson = qLower.endsWith('.json') ? qLower : `${qLower}.json`;
  const qStem = qLower.endsWith('.json') ? qLower.slice(0, -5) : qLower;

  const exactFileMatches: GlobalIndexEntry[] = [];
  const nameMatches: GlobalIndexEntry[] = [];

  for (const entry of Object.values(idx.entries)) {
    if (!entry.manifestPath || !existsSync(entry.manifestPath)) continue;
    const base = basename(entry.manifestPath).toLowerCase();
    if (base === qLower || base === qWithJson) {
      exactFileMatches.push(entry);
    } else if (entry.name.toLowerCase() === qStem) {
      nameMatches.push(entry);
    }
  }

  const matched = exactFileMatches.length > 0 ? exactFileMatches : nameMatches;
  if (matched.length === 0) return { kind: 'none' };
  if (matched.length === 1) {
    return {
      kind: 'found',
      manifestPath: matched[0]!.manifestPath!,
      entry: matched[0]!,
    };
  }
  return {
    kind: 'ambiguous',
    candidates: matched.sort((a, b) =>
      (a.manifestPath ?? '').localeCompare(b.manifestPath ?? ''),
    ),
  };
}

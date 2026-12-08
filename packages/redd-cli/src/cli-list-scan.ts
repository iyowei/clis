/**
 * redd CLI 实例盘点扫描器 (供 `cli-list.ts` 消费):
 * - 默认模式: 只读查询全局 XDG `index.json`, 实时核对磁盘清单与伴生锁在位状态及跨实例/跨工具端口冲突;
 * - `--local` 模式: 仅扫描当前目录清单及其同目录 `<stem>.lock.json` 伴生锁 (绝不读取或暴露任何口令)。
 */
import { existsSync, lstatSync, readFileSync, readdirSync } from 'node:fs';
import { basename, join } from 'node:path';

import { type Locale, sanitizeCliText } from '@iyowei/cli-i18n';
import {
  type EndpointSummary,
  type GlobalConflictReport,
  type InstanceHealthStatus,
  buildEndpointsFromTargets,
  detectEndpointConflicts,
  queryGlobalInstances,
} from '@iyowei/db-state';
import { deriveCompanionLockPath, readInstanceLock } from '@iyowei/redd';

import type { WorkspaceScope } from './workspace.ts';

export type WorkspaceInstanceStatus =
  InstanceHealthStatus | 'manifest-only' | 'invalid';

export interface WorkspaceInstanceSummary {
  status: WorkspaceInstanceStatus;
  tool: 'redd';
  storage: 'local-lock' | 'global-only';
  deployId?: string;
  manifestFile?: string;
  manifestPath: string | null;
  lockPath?: string;
  mode?: string;
  name?: string;
  persistence?: string;
  fingerprint?: string;
  endpoints: EndpointSummary[];
  updatedAt?: string;
  error?: string;
}

export interface WorkspaceInventory {
  scope: WorkspaceScope;
  stateDir: string;
  indexFile: string;
  workDir: string;
  instances: WorkspaceInstanceSummary[];
  conflicts: GlobalConflictReport[];
}

const MAX_MANIFEST_BYTES = 256 * 1024;
const EXCLUDED_SUFFIXES = ['.lock.json', '.schema.json', '.example.json'];

const isRegularNonSymlinkFile = (p: string): boolean => {
  try {
    const st = lstatSync(p);
    return !st.isSymbolicLink() && st.isFile();
  } catch {
    return false;
  }
};

const peekLockTool = (lockPath: string): string | null => {
  try {
    const st = lstatSync(lockPath);
    if (st.isSymbolicLink() || !st.isFile() || st.size > MAX_MANIFEST_BYTES) {
      return null;
    }
    const raw = JSON.parse(
      readFileSync(lockPath, 'utf8').replace(/^\uFEFF/, ''),
    ) as Record<string, unknown>;
    return typeof raw.tool === 'string' ? raw.tool : null;
  } catch {
    return null;
  }
};

const isRegularDir = (p: string): boolean => {
  try {
    const st = lstatSync(p);
    return !st.isSymbolicLink() && st.isDirectory();
  } catch {
    return false;
  }
};

/** 扫描全局 XDG `index.json` 与对端工具端口冲突 (默认 `redd ls` 路径) */
export const scanGlobalInventory = (opts: {
  stateDir: string;
  peerStateDir?: string | null;
  workDir: string;
  locale?: Locale;
}): WorkspaceInventory => {
  const queried = queryGlobalInstances({
    tool: 'redd',
    stateDir: opts.stateDir,
    peerStateDir: opts.peerStateDir,
    locale: opts.locale,
  });

  const instances: WorkspaceInstanceSummary[] = queried.instances.map(
    (item) => {
      const e = item.entry;
      return {
        status: item.status,
        tool: 'redd',
        storage: e.storage,
        deployId: `${e.mode}-${e.name}`,
        ...(e.manifestPath ? { manifestFile: basename(e.manifestPath) } : {}),
        manifestPath: e.manifestPath,
        lockPath: e.lockPath,
        mode: e.mode,
        name: e.name,
        fingerprint: e.fingerprint,
        endpoints: e.endpoints,
        updatedAt: e.updatedAt,
      };
    },
  );

  return {
    scope: 'global',
    stateDir: queried.stateDir,
    indexFile: queried.indexFile,
    workDir: opts.workDir,
    instances,
    conflicts: queried.conflicts,
  };
};

/** 只读扫描当前目录清单与伴生锁 (`redd ls --local`) */
export const scanLocalInventory = (opts: {
  localDir: string;
  stateDir: string;
  indexFile: string;
  locale?: Locale;
}): WorkspaceInventory => {
  const { localDir, stateDir, indexFile, locale } = opts;
  if (!isRegularDir(localDir)) {
    return {
      scope: 'local',
      stateDir,
      indexFile,
      workDir: localDir,
      instances: [],
      conflicts: [],
    };
  }

  let entries: string[];
  try {
    entries = readdirSync(localDir).sort();
  } catch {
    entries = [];
  }

  const instances: WorkspaceInstanceSummary[] = [];
  for (const name of entries) {
    const lower = name.toLowerCase();
    if (!lower.endsWith('.json')) continue;
    if (EXCLUDED_SUFFIXES.some((s) => lower.endsWith(s))) continue;
    const manifestPath = join(localDir, name);
    if (!isRegularNonSymlinkFile(manifestPath)) continue;

    try {
      const st = lstatSync(manifestPath);
      if (st.size > MAX_MANIFEST_BYTES) continue;
      const parsed = JSON.parse(
        readFileSync(manifestPath, 'utf8').replace(/^\uFEFF/, ''),
      ) as Record<string, unknown>;
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
        continue;
      }
      const lockPath = deriveCompanionLockPath(manifestPath);
      const hasLock = existsSync(lockPath);
      if (hasLock && peekLockTool(lockPath) === 'codd') continue;
      const mode = typeof parsed.mode === 'string' ? parsed.mode : undefined;
      const instName =
        typeof parsed.name === 'string' ? parsed.name : undefined;
      const persistence =
        typeof parsed.persistence === 'string' ? parsed.persistence : undefined;
      const isReddShape =
        mode !== undefined &&
        ['single', 'sentinel', 'k8s-single', 'k8s-sentinel'].includes(mode) &&
        Array.isArray(parsed.apps) &&
        !(parsed.apps.length === 0 && lower.startsWith('mongodb')) &&
        parsed.apps.every(
          (a) =>
            a !== null &&
            typeof a === 'object' &&
            typeof (a as Record<string, unknown>).name === 'string' &&
            typeof (a as Record<string, unknown>).db !== 'string',
        );
      if (!isReddShape && !hasLock) continue;

      let lock = null;
      let lockErr: string | undefined;
      if (hasLock) {
        try {
          lock = readInstanceLock(lockPath, locale);
        } catch (err) {
          lockErr = err instanceof Error ? err.message : String(err);
        }
      }
      const endpoints = lock ? buildEndpointsFromTargets(lock.targets) : [];
      let status: WorkspaceInstanceStatus = 'manifest-only';
      if (lockErr) status = 'invalid';
      else if (lock) status = 'active';
      instances.push({
        status,
        tool: 'redd',
        storage: 'local-lock',
        manifestFile: name,
        manifestPath,
        ...(hasLock ? { lockPath } : {}),
        ...(mode ? { mode } : {}),
        ...(instName ? { name: instName } : {}),
        ...(persistence ? { persistence } : {}),
        ...(mode && instName ? { deployId: `${mode}-${instName}` } : {}),
        ...(lock
          ? { fingerprint: lock.fingerprint, updatedAt: lock.updatedAt }
          : {}),
        endpoints,
        ...(lockErr ? { error: sanitizeCliText(lockErr) } : {}),
      });
    } catch {
      // 非 JSON 或无关配置文件跳过
    }
  }

  const active = instances.filter(
    (i) => i.fingerprint && i.endpoints.length > 0,
  );
  const candidates = active.map((i) => ({
    fingerprint: i.fingerprint!,
    tool: 'redd' as const,
    name: i.name ?? i.manifestFile ?? '',
    manifestPath: i.manifestPath,
    endpoints: i.endpoints,
  }));
  const conflicts: GlobalConflictReport[] = [];
  const seenPairs = new Set<string>();
  for (const item of active) {
    for (const hit of detectEndpointConflicts({
      currentTool: 'redd',
      currentFingerprint: item.fingerprint!,
      currentEndpoints: item.endpoints,
      candidates,
    })) {
      const pair = [item.fingerprint!, hit.otherFingerprint].sort().join('|');
      const key = `${pair}|${hit.hostKey}|${hit.port}|${hit.kind}`;
      if (seenPairs.has(key)) continue;
      seenPairs.add(key);
      conflicts.push({
        ...hit,
        sourceTool: 'redd',
        sourceName: item.name ?? item.manifestFile ?? '',
        sourceFingerprint: item.fingerprint!,
        sourceManifestPath: item.manifestPath,
      });
    }
  }

  return {
    scope: 'local',
    stateDir,
    indexFile,
    workDir: localDir,
    instances,
    conflicts,
  };
};

/**
 * 服务优先命名策略、前缀去重、无参清单智能探测与向导同名冲突 4 级语义推导。
 */
import { existsSync, lstatSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

import { extractSshHost } from './conflicts.ts';
import type { DbToolId } from './types.ts';

export const SERVICE_PREFIX: Readonly<Record<DbToolId, 'mongodb' | 'redis'>> = {
  codd: 'mongodb',
  redd: 'redis',
};

const EXCLUDED_SUFFIXES = ['.lock.json', '.schema.json', '.example.json'];

/**
 * 服务优先默认清单文件名 (带前缀去重):
 * - `codd`: `mongo`/`mongodb` -> `mongodb.json`; `mongodb-shared`/`mongo-prod` -> `mongodb-shared.json`/`mongodb-prod.json`;
 * - `redd`: `redis` -> `redis.json`; `redis-cache` -> `redis-cache.json`。
 */
export function defaultManifestFileName(tool: DbToolId, name: string): string {
  const prefix = SERVICE_PREFIX[tool];
  const lower = name.trim().toLowerCase();
  if (tool === 'codd') {
    if (lower === '' || lower === 'mongo' || lower === 'mongodb') {
      return 'mongodb.json';
    }
    if (lower.startsWith('mongodb-')) {
      const rest = lower.slice('mongodb-'.length);
      return rest ? `mongodb-${rest}.json` : 'mongodb.json';
    }
    if (lower.startsWith('mongo-')) {
      const rest = lower.slice('mongo-'.length);
      return rest ? `mongodb-${rest}.json` : 'mongodb.json';
    }
    return `mongodb-${lower}.json`;
  }
  if (lower === '' || lower === 'redis') return 'redis.json';
  if (lower.startsWith('redis-')) {
    const rest = lower.slice('redis-'.length);
    return rest ? `redis-${rest}.json` : 'redis.json';
  }
  return `${prefix}-${lower}.json`;
}

/**
 * 栈目录、备份目录与 Helm Release 公共前缀去重:
 * - `('mongo', 'mongo')` -> `'mongo'`
 * - `('mongo', 'mongodb-shared')` -> `'mongo-shared'`
 * - `('mongo', 'mongo-prod')` -> `'mongo-prod'`
 * - `('redis', 'redis-cache')` -> `'redis-cache'`
 * - `('mongo', 'shared')` -> `'mongo-shared'`
 */
export function dedupeStackNameSegment(
  stackPrefix: string,
  name: string,
): string {
  const cleanPrefix = stackPrefix.trim();
  const cleanName = name.trim();
  const pLower = cleanPrefix.toLowerCase();
  const nLower = cleanName.toLowerCase();

  const aliases =
    pLower === 'mongo' || pLower === 'mongodb'
      ? ['mongodb', 'mongo']
      : [pLower];

  if (aliases.includes(nLower)) return cleanPrefix;

  for (const alias of aliases) {
    const needle = `${alias}-`;
    if (nLower.startsWith(needle) && cleanName.length > needle.length) {
      return `${cleanPrefix}-${cleanName.slice(needle.length)}`;
    }
  }
  return `${cleanPrefix}-${cleanName}`;
}

/** 构造带实例指纹的隔离目录名 (`<dedupedBase>[-<nodeSuffix>]-<fingerprint>`) */
export function formatScopedStackBase(
  stackPrefix: string,
  name: string,
  fingerprint: string,
  nodeSuffix?: string,
): string {
  const base = dedupeStackNameSegment(stackPrefix, name);
  return nodeSuffix
    ? `${base}-${nodeSuffix}-${fingerprint}`
    : `${base}-${fingerprint}`;
}

/** 构造默认 K8s Helm Release 名称 (含前缀去重, 超出上限自动裁剪基础段保留完整指纹) */
export function formatDefaultReleaseName(
  stackPrefix: string,
  name: string,
  fingerprint: string,
  maxLength = 43,
): string {
  const base = dedupeStackNameSegment(stackPrefix, name);
  const full = `${base}-${fingerprint}`;
  if (full.length <= maxLength) return full;
  const maxBaseLen = Math.max(1, maxLength - fingerprint.length - 1);
  const trimmedBase = base.slice(0, maxBaseLen).replace(/-+$/, '') || 'db';
  return `${trimmedBase}-${fingerprint}`;
}

export interface ManifestConflictSummary {
  host?: string;
  namespace?: string;
  memoryGb?: number;
  workload?: string;
}

/** 从任意 codd/redd 清单对象中提取用于同名冲突 4 级推导的摘要字段 */
export function extractConflictSummary(
  manifest: unknown,
): ManifestConflictSummary {
  if (
    manifest === null ||
    typeof manifest !== 'object' ||
    Array.isArray(manifest)
  ) {
    return {};
  }
  const obj = manifest as Record<string, unknown>;
  const summary: ManifestConflictSummary = {};

  if (Array.isArray(obj.nodes) && obj.nodes.length > 0) {
    const first = obj.nodes[0];
    if (first !== null && typeof first === 'object' && !Array.isArray(first)) {
      const n = first as Record<string, unknown>;
      if (typeof n.sshTarget === 'string' && n.sshTarget.trim() !== '') {
        summary.host = extractSshHost(n.sshTarget);
      } else if (typeof n.host === 'string' && n.host.trim() !== '') {
        summary.host = n.host.trim().toLowerCase();
      }
    }
  }
  if (
    obj.k8s !== null &&
    typeof obj.k8s === 'object' &&
    !Array.isArray(obj.k8s)
  ) {
    const ns = (obj.k8s as Record<string, unknown>).namespace;
    if (typeof ns === 'string' && ns.trim() !== '') {
      summary.namespace = ns.trim().toLowerCase();
    }
  }
  if (
    obj.hardware !== null &&
    typeof obj.hardware === 'object' &&
    !Array.isArray(obj.hardware)
  ) {
    const hw = obj.hardware as Record<string, unknown>;
    if (typeof hw.memoryGb === 'number' && Number.isFinite(hw.memoryGb)) {
      summary.memoryGb = hw.memoryGb;
    }
    if (typeof hw.workload === 'string' && hw.workload.trim() !== '') {
      summary.workload = hw.workload.trim().toLowerCase();
    }
  }
  return summary;
}

const sanitizeDnsFragment = (raw: string, maxLen = 24): string =>
  raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, maxLen)
    .replace(/-+$/g, '');

const formatMemoryToken = (memoryGb: number): string => {
  if (memoryGb < 1) {
    return `${Math.max(1, Math.round(memoryGb * 1024))}m`;
  }
  if (Number.isInteger(memoryGb)) return `${memoryGb}g`;
  return `${String(memoryGb).replace('.', 'p')}g`;
};

export interface ConflictSuggestion {
  fileName: string;
  reason: 'host' | 'memory' | 'workload' | 'sequence';
}

/**
 * 向导保存清单遇同名冲突时的 4 级语义推导:
 * 1. 宿主机 / K8s namespace 不同 -> `<stem>-<host>.json`
 * 2. 内存配额不同 -> `<stem>-<memory>.json` (如 `4g` / `512m`)
 * 3. 负载特征不同 -> `<stem>-<workload>.json`
 * 4. 兜底递增编号 -> `<stem>-2.json`, `-3.json` ...
 */
export function suggestConflictFileName(opts: {
  tool: DbToolId;
  name: string;
  targetDir: string;
  existing: ManifestConflictSummary;
  next: ManifestConflictSummary;
  exists?: (fileName: string) => boolean;
}): ConflictSuggestion {
  const defaultFile = defaultManifestFileName(opts.tool, opts.name);
  const baseStem = defaultFile.slice(0, -'.json'.length);
  const isTaken =
    opts.exists ??
    ((fileName: string) => existsSync(join(opts.targetDir, fileName)));

  const existingHost = (
    opts.existing.host ||
    opts.existing.namespace ||
    ''
  ).toLowerCase();
  const nextHost = (opts.next.host || opts.next.namespace || '').toLowerCase();
  if (nextHost !== '' && nextHost !== existingHost) {
    const slug = sanitizeDnsFragment(nextHost);
    if (slug !== '') {
      const candidate = `${baseStem}-${slug}.json`;
      if (!isTaken(candidate)) return { fileName: candidate, reason: 'host' };
    }
  }

  if (
    opts.next.memoryGb !== undefined &&
    opts.next.memoryGb !== opts.existing.memoryGb
  ) {
    const token = formatMemoryToken(opts.next.memoryGb);
    const candidate = `${baseStem}-${token}.json`;
    if (!isTaken(candidate)) return { fileName: candidate, reason: 'memory' };
  }

  if (
    opts.next.workload !== undefined &&
    opts.next.workload !== '' &&
    opts.next.workload !== opts.existing.workload
  ) {
    const slug = sanitizeDnsFragment(opts.next.workload);
    if (slug !== '') {
      const candidate = `${baseStem}-${slug}.json`;
      if (!isTaken(candidate))
        return { fileName: candidate, reason: 'workload' };
    }
  }

  for (let n = 2; n < 10_000; n += 1) {
    const candidate = `${baseStem}-${n}.json`;
    if (!isTaken(candidate)) return { fileName: candidate, reason: 'sequence' };
  }
  return { fileName: `${baseStem}-${Date.now()}.json`, reason: 'sequence' };
}

export interface DetectedManifestCandidate {
  fileName: string;
  filePath: string;
}

export type ManifestDetectionResult =
  | { kind: 'exact'; fileName: string; filePath: string }
  | { kind: 'single'; fileName: string; filePath: string }
  | { kind: 'multiple'; candidates: DetectedManifestCandidate[] }
  | { kind: 'none' };

const isRegularNonSymlinkFile = (absPath: string): boolean => {
  try {
    const st = lstatSync(absPath);
    return !st.isSymbolicLink() && st.isFile();
  } catch {
    return false;
  }
};

const isExcludedManifestName = (lowerName: string): boolean =>
  EXCLUDED_SUFFIXES.some((suffix) => lowerName.endsWith(suffix));

/**
 * 无参运行智能探测 (当前目录):
 * 1. 精确默认名 `./mongodb.json` (或 `./redis.json`) 优先;
 * 2. 扫描 `./mongodb-*.json` (或 `./redis-*.json`), 严格排除 `*.lock.json` / `*.schema.json` / `*.example.json` 并经 `lstatSync` 跳过符号链接与非普通文件;
 * 3. 无匹配返回 `{ kind: 'none' }`。
 */
export function detectManifestsInDir(
  tool: DbToolId,
  dir: string,
): ManifestDetectionResult {
  const prefix = SERVICE_PREFIX[tool];
  const exactName = `${prefix}.json`;
  const exactPath = join(dir, exactName);
  if (isRegularNonSymlinkFile(exactPath)) {
    return { kind: 'exact', fileName: exactName, filePath: exactPath };
  }

  let entries: string[];
  try {
    entries = readdirSync(dir);
  } catch {
    return { kind: 'none' };
  }

  const dashPrefix = `${prefix}-`;
  const candidates: DetectedManifestCandidate[] = [];
  for (const name of entries.sort()) {
    const lower = name.toLowerCase();
    if (!lower.startsWith(dashPrefix) || !lower.endsWith('.json')) continue;
    if (isExcludedManifestName(lower)) continue;
    const absPath = join(dir, name);
    if (!isRegularNonSymlinkFile(absPath)) continue;
    candidates.push({ fileName: name, filePath: absPath });
  }

  if (candidates.length === 0) return { kind: 'none' };
  if (candidates.length === 1) {
    return {
      kind: 'single',
      fileName: candidates[0]!.fileName,
      filePath: candidates[0]!.filePath,
    };
  }
  return { kind: 'multiple', candidates };
}

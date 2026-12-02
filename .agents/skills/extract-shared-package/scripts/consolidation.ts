/**
 * 收口前包拓扑整合检测器 (Post-Extraction Consolidation & Granularity Audit):
 * 防止贪心单轮抽包留下「包装税 > 隔离收益」的袖珍微库碎片 (如多个同域小私库高度共消费且互相依附),
 * 同时以严格安全守卫拦截把正交子系统拼成垃圾桶包 (`utils`/`common`)。
 *
 * 识别三种确定性拓扑重组信号 (仅面向 `"private": true` 的活跃 `shared-lib`, 绝不触碰公开包):
 * 1. `parent-absorbs-leaf`: 袖珍无外部依赖轻量微库仅被单个更大 `shared-lib` 直接依赖 -> 建议由父库内联吸收;
 * 2. `cohesive-family-merge`: 多座同层轻量微库高共消费重合 / 存在内部直连依赖 / 同前缀且合体规模受控 -> 建议合并为单一内聚家族私库;
 * 3. `subpath-family-package`: 同前缀且高共消费的微库含纯核与轻宿主 I/O 混合 -> 建议评估多子路径 exports 聚合包而非粗暴扁平合并。
 */
import { existsSync } from 'node:fs';
import { join } from 'node:path';

import { sha256Short } from './fingerprint.ts';
import type {
  ConsolidationCandidate,
  ConsolidationMember,
  ConsolidationPattern,
  ExtractLedger,
  FileProfile,
  SideEffectTag,
  WorkspaceGraph,
  WorkspacePackageNode,
} from './types.ts';
import { computeTransitiveConsumerDomains } from './workspace-graph.ts';

const MAX_MICRO_LIB_SLOC = 450;
const MAX_LEAF_ABSORB_SLOC = 300;
const MAX_COMBINED_SLOC = 1400;
const GENERIC_PREFIXES = new Set([
  'cli',
  'lib',
  'core',
  'pkg',
  'app',
  'shared',
  'internal',
  'node',
  'bun',
]);
const LIGHTWEIGHT_EFFECTS = new Set<SideEffectTag>(['pure', 'tty', 'env']);
const BOILERPLATE_CANDIDATES = [
  'package.json',
  'tsconfig.json',
  'tsconfig.build.json',
  'README.md',
  'scripts/build.ts',
] as const;

interface ActiveSharedLibProfile {
  node: WorkspacePackageNode;
  srcSloc: number;
  fileCount: number;
  boilerplateFiles: number;
  directConsumers: string[];
  transitiveBusinessConsumers: string[];
  transitiveConsumerDomains: string[];
  internalSharedDeps: string[];
  sideEffects: SideEffectTag[];
  isLightweight: boolean;
  prefix: string | null;
}

function consolidationFingerprint(pkgNames: readonly string[]): string {
  const sorted = [...pkgNames].sort().join('|');
  return `consolidate::${sha256Short(sorted, 12)}`;
}

function roundTwo(value: number): number {
  return Math.round(value * 100) / 100;
}

function extractFamilyPrefix(pkgName: string): string | null {
  const bare = pkgName.replace(/^@[^/]+\//, '').toLowerCase();
  const dash = bare.indexOf('-');
  if (dash <= 0) return null;
  const head = bare.slice(0, dash);
  return head.length >= 2 && !GENERIC_PREFIXES.has(head) ? head : null;
}

function jaccard(a: readonly string[], b: readonly string[]): number {
  const setA = new Set(a);
  const setB = new Set(b);
  if (setA.size === 0 && setB.size === 0) return 0;
  let inter = 0;
  for (const x of setA) {
    if (setB.has(x)) inter += 1;
  }
  const union = setA.size + setB.size - inter;
  return union === 0 ? 0 : inter / union;
}

function buildActiveSharedLibProfiles(
  repoRoot: string,
  graph: WorkspaceGraph,
  files: readonly FileProfile[],
): ActiveSharedLibProfile[] {
  const sharedNames = new Set(
    graph.packages.filter((p) => p.layer === 'shared-lib').map((p) => p.name),
  );
  const profiles: ActiveSharedLibProfile[] = [];

  for (const node of graph.packages) {
    if (node.layer !== 'shared-lib' || !node.isPrivate) continue;
    const reach = computeTransitiveConsumerDomains(graph, node.name);
    if (reach.transitiveConsumerDomains.length < 2) continue;

    const pkgFiles = files.filter((f) => f.pkgName === node.name && !f.isInfra);
    const srcSloc = pkgFiles.reduce((sum, f) => sum + f.sloc, 0);
    const effects = new Set<SideEffectTag>();
    for (const f of pkgFiles) {
      for (const eff of f.sideEffects) effects.add(eff);
    }
    const sideEffects = [...effects].sort();
    const isLightweight = sideEffects.every((e) => LIGHTWEIGHT_EFFECTS.has(e));
    let boilerplateFiles = 0;
    for (const rel of BOILERPLATE_CANDIDATES) {
      if (existsSync(join(repoRoot, node.dir, rel))) boilerplateFiles += 1;
    }

    profiles.push({
      node,
      srcSloc,
      fileCount: pkgFiles.length,
      boilerplateFiles,
      directConsumers: reach.directConsumers,
      transitiveBusinessConsumers: reach.transitiveBusinessConsumers,
      transitiveConsumerDomains: reach.transitiveConsumerDomains,
      internalSharedDeps: node.internalDeps
        .filter((d) => sharedNames.has(d))
        .sort(),
      sideEffects,
      isLightweight,
      prefix: extractFamilyPrefix(node.name),
    });
  }
  return profiles.sort((a, b) => a.node.name.localeCompare(b.node.name));
}

function toMember(p: ActiveSharedLibProfile): ConsolidationMember {
  return {
    pkgName: p.node.name,
    pkgDir: p.node.dir,
    srcSloc: p.srcSloc,
    fileCount: p.fileCount,
    directConsumerCount: p.directConsumers.length,
    sideEffects: p.sideEffects,
    internalSharedDeps: p.internalSharedDeps,
  };
}

/** 生成用于台账抑制失活的成员结构快照 (任一成员 SLOC / 消费者 / 内部依赖变化时自动解封) */
export function buildConsolidationMemberDigests(
  candidate: Pick<ConsolidationCandidate, 'members'>,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of candidate.members) {
    out[m.pkgName] =
      `${m.srcSloc}|${m.fileCount}|${m.directConsumerCount}|${m.internalSharedDeps.join(',')}`;
  }
  return out;
}

function checkSuppression(
  fp: string,
  members: readonly ConsolidationMember[],
  ledger: ExtractLedger,
): { suppressed: boolean; suppressReason?: string } {
  const rec = ledger.records.find((r) => r.fingerprint === fp);
  if (
    rec === undefined ||
    (rec.status !== 'rejected' && rec.status !== 'deferred')
  ) {
    return { suppressed: false };
  }
  const current = buildConsolidationMemberDigests({ members: [...members] });
  const keys = Object.keys(current);
  const unchanged =
    Object.keys(rec.memberDigests).length === keys.length &&
    keys.every((k) => rec.memberDigests[k] === current[k]);
  if (!unchanged) return { suppressed: false };
  return { suppressed: true, suppressReason: `${rec.status}: ${rec.reason}` };
}

function areMicroLibsAffine(
  a: ActiveSharedLibProfile,
  b: ActiveSharedLibProfile,
): { linked: boolean; mixedTier: boolean; intraEdge: boolean } {
  if (a.node.externalDeps.join(',') !== b.node.externalDeps.join(',')) {
    return { linked: false, mixedTier: false, intraEdge: false };
  }
  const intraEdge =
    a.internalSharedDeps.includes(b.node.name) ||
    b.internalSharedDeps.includes(a.node.name);
  const samePrefix = a.prefix !== null && a.prefix === b.prefix;
  const directJac = jaccard(a.directConsumers, b.directConsumers);
  const bizJac = jaccard(
    a.transitiveBusinessConsumers,
    b.transitiveBusinessConsumers,
  );
  const overlap = Math.max(directJac, bizJac);

  if (a.isLightweight !== b.isLightweight) {
    const linked = samePrefix && intraEdge && overlap >= 0.75;
    return { linked, mixedTier: true, intraEdge };
  }
  if (!a.isLightweight && !(samePrefix && intraEdge)) {
    return { linked: false, mixedTier: false, intraEdge };
  }
  const strongCohesion =
    (intraEdge && overlap >= 0.4) ||
    (samePrefix && overlap >= 0.5) ||
    (directJac >= 0.75 && a.srcSloc <= 300 && b.srcSloc <= 300);
  return { linked: strongCohesion, mixedTier: false, intraEdge };
}

function buildFamilyCandidate(
  group: readonly ActiveSharedLibProfile[],
  mixedTier: boolean,
  ledger: ExtractLedger,
): ConsolidationCandidate {
  const sorted = [...group].sort((a, b) =>
    a.node.name.localeCompare(b.node.name),
  );
  const members = sorted.map(toMember);
  const fp = consolidationFingerprint(members.map((m) => m.pkgName));
  const totalSrcSloc = sorted.reduce((sum, p) => sum + p.srcSloc, 0);
  const memberSet = new Set(sorted.map((p) => p.node.name));
  let intraEdgeCount = 0;
  let jacSum = 0;
  let pairCount = 0;
  for (let i = 0; i < sorted.length; i += 1) {
    for (const dep of sorted[i]!.internalSharedDeps) {
      if (memberSet.has(dep)) intraEdgeCount += 1;
    }
    for (let j = i + 1; j < sorted.length; j += 1) {
      jacSum += jaccard(
        sorted[i]!.transitiveBusinessConsumers,
        sorted[j]!.transitiveBusinessConsumers,
      );
      pairCount += 1;
    }
  }
  const avgConsumerJaccard = pairCount === 0 ? 0 : roundTwo(jacSum / pairCount);
  const prefixes = new Set(sorted.map((p) => p.prefix).filter(Boolean));
  const sharedPrefix = prefixes.size === 1 ? ([...prefixes][0] ?? null) : null;
  const pattern: ConsolidationPattern = mixedTier
    ? 'subpath-family-package'
    : 'cohesive-family-merge';
  const sup = checkSuppression(fp, members, ledger);
  const names = members.map((m) => m.pkgName).join(' + ');
  const reason =
    pattern === 'subpath-family-package'
      ? `同前缀微库 (${names}) 合计 ${totalSrcSloc} SLOC、业务消费重合度 ${avgConsumerJaccard}、含纯核与宿主 I/O 分层, 建议评估合并为带子路径 exports 的统一家族私库以消减 ${members.length - 1} 套建包包装税`
      : `袖珍同域私库 (${names}) 合计仅 ${totalSrcSloc} SLOC、业务消费重合度 ${avgConsumerJaccard}、库间直连边 ${intraEdgeCount} 条, 建议合并为单一内聚私库 (消减 ${members.length - 1} 套重复包壳与依赖声明, 依赖 sideEffects: false 按需 tree-shake)`;

  return {
    fingerprint: fp,
    pattern,
    members,
    totalSrcSloc,
    avgConsumerJaccard,
    intraEdgeCount,
    sharedPrefix,
    sideEffectTierMixed: mixedTier,
    redundantShellCount: members.length - 1,
    suppressed: sup.suppressed,
    suppressReason: sup.suppressReason,
    reason,
  };
}

/** 扫描全仓活跃私有 shared-lib 拓扑, 检出可收口整合的袖珍微库簇与可吸收子叶库 */
export function collectConsolidationCandidates(
  repoRoot: string,
  graph: WorkspaceGraph,
  files: readonly FileProfile[],
  ledger: ExtractLedger,
): ConsolidationCandidate[] {
  const profiles = buildActiveSharedLibProfiles(repoRoot, graph, files);
  const byName = new Map(profiles.map((p) => [p.node.name, p]));
  const candidates: ConsolidationCandidate[] = [];
  const absorbedLeaves = new Set<string>();

  // Pass 1: 层级吸收 (仅被唯一更大私有 shared-lib 直接依赖的袖珍轻量微库)
  for (const leaf of profiles) {
    if (
      leaf.srcSloc > MAX_LEAF_ABSORB_SLOC ||
      !leaf.isLightweight ||
      leaf.node.externalDeps.length > 0 ||
      leaf.directConsumers.length !== 1
    ) {
      continue;
    }
    const parent = byName.get(leaf.directConsumers[0]!);
    if (parent === undefined || parent.srcSloc <= leaf.srcSloc) continue;
    absorbedLeaves.add(leaf.node.name);
    const pair = [parent, leaf].sort((a, b) =>
      a.node.name.localeCompare(b.node.name),
    );
    const members = pair.map(toMember);
    const fp = consolidationFingerprint(members.map((m) => m.pkgName));
    const sup = checkSuppression(fp, members, ledger);
    candidates.push({
      fingerprint: fp,
      pattern: 'parent-absorbs-leaf',
      members,
      totalSrcSloc: parent.srcSloc + leaf.srcSloc,
      avgConsumerJaccard: 1,
      intraEdgeCount: 1,
      sharedPrefix:
        parent.prefix !== null && parent.prefix === leaf.prefix
          ? parent.prefix
          : null,
      sideEffectTierMixed: parent.isLightweight !== leaf.isLightweight,
      redundantShellCount: 1,
      suppressed: sup.suppressed,
      suppressReason: sup.suppressReason,
      reason: `袖珍私库 ${leaf.node.name} (${leaf.srcSloc} SLOC) 仅被唯一私有共享库 ${parent.node.name} 直接依赖 (无独立直连业务消费方), 建议作为内部子模块吸收进 ${parent.node.name} 消除冗余包壳`,
    });
  }

  // Pass 2: 同域袖珍微库连通分量聚合
  const microLibs = profiles.filter(
    (p) => !absorbedLeaves.has(p.node.name) && p.srcSloc <= MAX_MICRO_LIB_SLOC,
  );
  const adj = new Map<string, Array<{ target: string; mixedTier: boolean }>>();
  for (const p of microLibs) adj.set(p.node.name, []);
  for (let i = 0; i < microLibs.length; i += 1) {
    for (let j = i + 1; j < microLibs.length; j += 1) {
      const a = microLibs[i]!;
      const b = microLibs[j]!;
      const rel = areMicroLibsAffine(a, b);
      if (!rel.linked) continue;
      adj
        .get(a.node.name)!
        .push({ target: b.node.name, mixedTier: rel.mixedTier });
      adj
        .get(b.node.name)!
        .push({ target: a.node.name, mixedTier: rel.mixedTier });
    }
  }

  const visited = new Set<string>();
  for (const start of microLibs) {
    if (visited.has(start.node.name)) continue;
    const queue = [start.node.name];
    const comp: ActiveSharedLibProfile[] = [];
    let mixedTier = false;
    visited.add(start.node.name);
    while (queue.length > 0) {
      const cur = queue.shift()!;
      const node = byName.get(cur);
      if (node !== undefined) comp.push(node);
      for (const edge of adj.get(cur) ?? []) {
        if (edge.mixedTier) mixedTier = true;
        if (!visited.has(edge.target)) {
          visited.add(edge.target);
          queue.push(edge.target);
        }
      }
    }
    if (comp.length < 2) continue;
    const combinedSloc = comp.reduce((sum, p) => sum + p.srcSloc, 0);
    if (combinedSloc > MAX_COMBINED_SLOC) continue;
    candidates.push(buildFamilyCandidate(comp, mixedTier, ledger));
  }

  return candidates.sort(
    (a, b) =>
      b.redundantShellCount - a.redundantShellCount ||
      a.totalSrcSloc - b.totalSrcSloc ||
      a.fingerprint.localeCompare(b.fingerprint),
  );
}

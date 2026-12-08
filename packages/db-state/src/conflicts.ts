/**
 * 跨实例与跨工具「同宿主机 + 同端口」端点归一化与碰撞检测。
 */
import type { TargetSummary } from './lock-file.ts';
import { type DbStateLocale, type DbToolId, dbLoc } from './types.ts';

export type EndpointKind =
  'data' | 'sentinel' | 'k8s-nodeport' | 'k8s-clusterip';

export interface EndpointSummary {
  hostKey: string;
  sshTarget?: string;
  host: string;
  bindIp?: string;
  networkMode?: 'bridge' | 'host';
  port: number;
  kind: EndpointKind;
  namespace?: string;
  releaseName?: string;
}

export interface ConflictCandidateEntry {
  fingerprint: string;
  tool: DbToolId;
  name: string;
  manifestPath: string | null;
  endpoints: readonly EndpointSummary[];
}

export interface EndpointConflict {
  hostKey: string;
  port: number;
  kind: EndpointKind;
  otherTool: DbToolId;
  otherName: string;
  otherFingerprint: string;
  otherManifestPath: string | null;
}

const LOCAL_HOSTS = new Set(['127.0.0.1', 'localhost', '::1']);
const SSH_VALUE_FLAGS = new Set(['-p', '-i', '-l', '-F', '-J', '-o']);

/** 从 sshTarget 文本中提取规范主机名 (剥离 ssh 前缀、-p/-i 等参数与 user@) */
export function extractSshHost(sshTarget: string): string {
  const tokens = sshTarget.trim().split(/\s+/).filter(Boolean);
  let start = 0;
  if (tokens[0] === 'ssh') start = 1;

  let candidate = '';
  for (let i = start; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    if (SSH_VALUE_FLAGS.has(tok)) {
      i += 1;
      continue;
    }
    if (tok.startsWith('-')) continue;
    candidate = tok;
    break;
  }
  const atIdx = candidate.lastIndexOf('@');
  const rawHost = atIdx >= 0 ? candidate.slice(atIdx + 1) : candidate;
  return rawHost
    .replace(/^\[|\]$/g, '')
    .trim()
    .toLowerCase();
}

/** 统一宿主标识键 (`host:<lowerHost>` / `local`), 防 sshTarget 与直填 IP 命名空间分裂漏报 */
export function normalizeHostKey(opts: {
  sshTarget?: string;
  host?: string;
  bindIp?: string;
}): string {
  if (opts.sshTarget && opts.sshTarget.trim() !== '') {
    const sshHost = extractSshHost(opts.sshTarget);
    if (sshHost !== '') {
      return LOCAL_HOSTS.has(sshHost) ? 'local' : `host:${sshHost}`;
    }
  }
  const rawHost = (opts.host || opts.bindIp || '127.0.0.1')
    .replace(/^\[|\]$/g, '')
    .trim()
    .toLowerCase();
  if (LOCAL_HOSTS.has(rawHost)) return 'local';
  return `host:${rawHost}`;
}

/** 从伴生锁 `targets[]` 提取供全局索引与碰撞检测消费的纯无敏端点摘要 */
export function buildEndpointsFromTargets(
  targets: readonly TargetSummary[],
): EndpointSummary[] {
  const endpoints: EndpointSummary[] = [];
  for (const target of targets) {
    if (target.kind === 'podman') {
      const hostKey = normalizeHostKey({
        sshTarget: target.sshTarget,
        host: target.host,
        bindIp: target.bindIp,
      });
      const dataPort =
        target.networkMode === 'host' ? target.port : target.hostPort;
      const base: Omit<EndpointSummary, 'port' | 'kind'> = {
        hostKey,
        host: target.host,
        bindIp: target.bindIp,
        networkMode: target.networkMode,
      };
      if (target.sshTarget) base.sshTarget = target.sshTarget;
      endpoints.push({ ...base, port: dataPort, kind: 'data' });
      if (target.sentinelPort !== undefined) {
        endpoints.push({
          ...base,
          port: target.sentinelPort,
          kind: 'sentinel',
        });
      }
      continue;
    }
    if (target.nodePort !== undefined) {
      endpoints.push({
        hostKey: 'k8s-nodeport',
        host: target.namespace,
        port: target.nodePort,
        kind: 'k8s-nodeport',
        namespace: target.namespace,
        releaseName: target.releaseName,
      });
    }
    if (target.sentinelNodePort !== undefined) {
      endpoints.push({
        hostKey: 'k8s-nodeport',
        host: target.namespace,
        port: target.sentinelNodePort,
        kind: 'k8s-nodeport',
        namespace: target.namespace,
        releaseName: target.releaseName,
      });
    }
    // 始终登记 namespace/releaseName 身份端点, 确保同命名空间同名 Release 在 NodePort 与 ClusterIP 之间亦能检出碰撞
    endpoints.push({
      hostKey: `k8s-clusterip:${target.namespace}/${target.releaseName}`,
      host: target.namespace,
      port: target.port,
      kind: 'k8s-clusterip',
      namespace: target.namespace,
      releaseName: target.releaseName,
    });
  }
  return endpoints;
}

const isPodmanKind = (kind: EndpointKind): boolean =>
  kind === 'data' || kind === 'sentinel';

const endpointsCollide = (a: EndpointSummary, b: EndpointSummary): boolean => {
  if (a.kind === 'k8s-clusterip' || b.kind === 'k8s-clusterip') {
    return (
      a.kind === 'k8s-clusterip' &&
      b.kind === 'k8s-clusterip' &&
      a.namespace === b.namespace &&
      a.releaseName === b.releaseName
    );
  }
  if (a.kind === 'k8s-nodeport' || b.kind === 'k8s-nodeport') {
    return (
      a.kind === 'k8s-nodeport' &&
      b.kind === 'k8s-nodeport' &&
      a.port === b.port
    );
  }
  if (!isPodmanKind(a.kind) || !isPodmanKind(b.kind)) return false;
  if (a.hostKey !== b.hostKey || a.port !== b.port) return false;
  if (a.networkMode === 'host' || b.networkMode === 'host') return true;
  if (!a.bindIp || !b.bindIp) return true;
  if (a.bindIp === '0.0.0.0' || b.bindIp === '0.0.0.0') return true;
  return a.bindIp === b.bindIp;
};

/** 对比目标端点与其它活跃实例 (含同级另一数据库工具), 返回去重后的碰撞清单 */
export function detectEndpointConflicts(opts: {
  currentTool: DbToolId;
  currentFingerprint: string;
  currentEndpoints: readonly EndpointSummary[];
  candidates: readonly ConflictCandidateEntry[];
}): EndpointConflict[] {
  const conflicts: EndpointConflict[] = [];
  const seen = new Set<string>();

  for (const other of opts.candidates) {
    if (
      other.tool === opts.currentTool &&
      other.fingerprint === opts.currentFingerprint
    ) {
      continue;
    }
    for (const cur of opts.currentEndpoints) {
      for (const oth of other.endpoints) {
        if (!endpointsCollide(cur, oth)) continue;
        const dedupeKey = `${other.tool}:${other.fingerprint}:${cur.hostKey}:${cur.port}:${cur.kind}`;
        if (seen.has(dedupeKey)) continue;
        seen.add(dedupeKey);
        conflicts.push({
          hostKey: cur.hostKey,
          port: cur.port,
          kind: cur.kind,
          otherTool: other.tool,
          otherName: other.name,
          otherFingerprint: other.fingerprint,
          otherManifestPath: other.manifestPath,
        });
      }
    }
  }
  return conflicts;
}

/** 将端口/Release 冲突格式化为中英双语可操作告警 */
export function formatEndpointConflictWarning(
  conflict: EndpointConflict,
  locale?: DbStateLocale,
): string {
  const locPart = conflict.otherManifestPath
    ? ` (${conflict.otherManifestPath})`
    : '';
  if (conflict.kind === 'k8s-clusterip') {
    return dbLoc(
      locale,
      `K8s Release 冲突预警: ${conflict.hostKey} 与已有 ${conflict.otherTool} 实例 '${conflict.otherName}' (${conflict.otherFingerprint})${locPart} 重名, 请改用不同的 releaseName 或 namespace`,
      `K8s release conflict: ${conflict.hostKey} collides with existing ${conflict.otherTool} instance '${conflict.otherName}' (${conflict.otherFingerprint})${locPart}; choose a distinct releaseName or namespace`,
    );
  }
  return dbLoc(
    locale,
    `端口冲突预警: ${conflict.hostKey}:${conflict.port} (${conflict.kind}) 与已有 ${conflict.otherTool} 实例 '${conflict.otherName}' (${conflict.otherFingerprint})${locPart} 撞口, 请调整端口或绑定网卡后再部署`,
    `Port conflict warning: ${conflict.hostKey}:${conflict.port} (${conflict.kind}) collides with existing ${conflict.otherTool} instance '${conflict.otherName}' (${conflict.otherFingerprint})${locPart}; change port or bindIp before deploying`,
  );
}

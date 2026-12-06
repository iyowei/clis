/**
 * 单条靶向复测 (`--rule <id>`) 规划、匹配与别名等价模块 (`rules.ts`)。
 */
import { RimError } from './errors.ts';
import { type RimLocale, rimT } from './locale.ts';
import type {
  AuditPreset,
  DeviceMode,
  GateKind,
  ProbeId,
  RimConfig,
} from './types.ts';

const ALL_PROBES: readonly ProbeId[] = [
  'proto',
  'sec',
  'perf',
  'quality',
  'load',
];

export const KEBAB_AUDIT_RE = /^[a-z][a-z0-9-]{1,63}$/;
const PERF_RULE_RE =
  /^(?:perf|lighthouse):(mobile|desktop):(performance|accessibility|best-practices|seo|long-tasks|tbt|cls|runtime)$/;
const WAIVED_LH_RE = /^lighthouse:(mobile|desktop):waived:[a-z0-9-]+$/;

const KNOWN_PROTO_RULES: ReadonlySet<string> = new Set([
  'proto:status',
  'proto:ttfb',
  'proto:encoding-required',
  'proto:compression',
  'proto:compression-no-br',
  'proto:compression-none',
  'proto:vary-accept-encoding',
  'proto:etag-304',
  'proto:validators-missing',
  'proto:html-cache-immutable',
  'proto:html-cache-missing',
  'proto:html-br-budget',
  'proto:first-packet-iw10',
  'proto:first-packet-quic',
  'proto:asset-immutable',
  'proto:preload-broken',
  'proto:critical-br-budget',
  'proto:h3-mtu-blackhole',
  'proto:h2-h3-failed',
  'proto:h3-negotiation',
  'proto:h2-h3-mtu',
  'proto:unreachable',
]);

const KNOWN_SEC_RULES: ReadonlySet<string> = new Set([
  'sec:csp-missing',
  'sec:csp-script-src-missing',
  'sec:csp-script-unsafe-inline',
  'sec:csp-script-inline-safe',
  'sec:csp-script-unsafe-eval',
  'sec:csp-style-unsafe-inline',
  'sec:csp-frame-ancestors',
  'sec:csp-base-uri',
  'sec:csp-object-src',
  'sec:hsts',
  'sec:hsts-short',
  'sec:x-content-type-options',
  'sec:x-frame-options',
  'sec:referrer-policy',
  'sec:coop',
  'sec:permissions-policy',
  'sec:tls',
  'sec:tls-legacy-protocol',
  'sec:tls-weak-cipher',
  'sec:tls-weak-key',
  'sec:tls-cert-invalid',
  'sec:tls-cert-expiry',
  'sec:tls-no-tls13',
  'sec:testssl',
  'sec:testssl-cert-expiry',
  'sec:unreachable',
]);

const KNOWN_QUALITY_RULES: ReadonlySet<string> = new Set([
  'quality:smoke',
  'smoke',
  'quality:dead-links',
  'quality:links',
  'quality:redirect-chain',
  'quality:broken-anchors',
  'quality:anchors',
  'quality:external-dead-links',
  'quality:external-links',
  'quality:axe',
  'quality:lychee',
]);

const KNOWN_LOAD_RULES: ReadonlySet<string> = new Set([
  'load:summary',
  'load:error-rate',
  'load:requires-allow-load',
]);

/** 归一化、去重并校验 `--rule` 过滤器数组 */
export function normalizeRuleFilters(
  rawRules: readonly string[] | undefined,
  locale: RimLocale = 'zh',
): string[] {
  if (rawRules === undefined || rawRules.length === 0) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const raw of rawRules) {
    if (typeof raw !== 'string') continue;
    for (const part of raw.split(',')) {
      const trimmed = part.trim();
      if (trimmed === '') continue;
      if (/[\0\r\n]/.test(trimmed)) {
        throw new RimError(
          'INVALID_ARGUMENT',
          rimT(
            locale,
            '规则过滤器 --rule 包含非法控制字符',
            'Rule filter --rule contains forbidden control characters',
          ),
        );
      }
      if (!seen.has(trimmed)) {
        seen.add(trimmed);
        out.push(trimmed);
      }
    }
  }
  return out;
}

/** 按规则前缀推断所属探针 (无前缀的审计项如 `color-contrast` 返回 `null`) */
export function inferProbeFromRuleId(ruleId: string): ProbeId | null {
  const lower = ruleId.trim().toLowerCase();
  if (lower.startsWith('proto:') || lower.startsWith('http:')) return 'proto';
  if (lower.startsWith('sec:')) return 'sec';
  if (lower.startsWith('perf:') || lower.startsWith('lighthouse:')) {
    return 'perf';
  }
  if (lower.startsWith('quality:') || lower === 'smoke') return 'quality';
  if (lower.startsWith('load:')) return 'load';
  return null;
}

/** 从规则 ID 提取显式设备档位 (`perf:mobile:*` / `lighthouse:desktop:*`) */
export function extractDeviceFromRuleId(ruleId: string): DeviceMode | null {
  const m = /^(?:perf|lighthouse):(mobile|desktop):/i.exec(ruleId.trim());
  if (m === null) return null;
  const d = m[1]!.toLowerCase();
  return d === 'mobile' || d === 'desktop' ? d : null;
}

/** 判断规则 ID 是否属于指定探针的已知有效规则集合 */
export function isKnownRuleForProbe(ruleId: string, probe: ProbeId): boolean {
  const lower = ruleId.trim().toLowerCase();
  if (probe === 'proto') {
    return (
      KNOWN_PROTO_RULES.has(lower) ||
      lower.startsWith('proto:route:') ||
      lower.startsWith('http:')
    );
  }
  if (probe === 'sec') {
    return (
      KNOWN_SEC_RULES.has(lower) ||
      lower.startsWith('sec:header:') ||
      lower.startsWith('sec:fingerprint-') ||
      lower.startsWith('sec:forbid-')
    );
  }
  if (probe === 'perf') {
    return (
      PERF_RULE_RE.test(lower) ||
      WAIVED_LH_RE.test(lower) ||
      KEBAB_AUDIT_RE.test(lower)
    );
  }
  if (probe === 'quality') {
    return KNOWN_QUALITY_RULES.has(lower) || KEBAB_AUDIT_RE.test(lower);
  }
  return KNOWN_LOAD_RULES.has(lower);
}

function canonicalRuleAliases(id: string): readonly string[] {
  const lower = id.trim().toLowerCase();
  if (lower === 'smoke') return ['smoke', 'quality:smoke'];
  if (lower === 'quality:smoke') return ['quality:smoke', 'smoke'];
  if (lower.startsWith('perf:')) {
    return [lower, `lighthouse:${lower.slice(5)}`];
  }
  if (lower.startsWith('lighthouse:')) {
    const rest = lower.slice(11);
    const waived = /^(mobile|desktop):waived:(.+)$/.exec(rest);
    if (waived !== null) return [lower, `perf:${rest}`, waived[2]!];
    return [lower, `perf:${rest}`];
  }
  return [lower];
}

/** 判断单条 finding/check ID 是否匹配规则模式 (支持别名等价与尾部 `*` 前缀通配) */
export function matchesRulePattern(
  findingId: string,
  pattern: string,
): boolean {
  const patAliases = canonicalRuleAliases(pattern);
  const idAliases = canonicalRuleAliases(findingId);
  for (const pat of patAliases) {
    if (pat.endsWith('*')) {
      const prefix = pat.slice(0, -1);
      if (idAliases.some((cand) => cand.startsWith(prefix))) return true;
    } else if (idAliases.includes(pat)) {
      return true;
    }
  }
  return false;
}

/** 判断 finding/check ID 是否命中任一规则模式 */
export function matchesAnyRule(
  findingId: string,
  rules: readonly string[],
): boolean {
  return rules.some((pat) => matchesRulePattern(findingId, pat));
}

function expandGateKind(kind: GateKind): readonly ProbeId[] {
  if (kind === 'http') return ['proto', 'sec'];
  if (kind === 'lighthouse') return ['perf'];
  if (kind === 'smoke') return ['quality'];
  return [kind];
}

export interface RuleSubstageHints {
  readonly protoWantH2H3: boolean;
  readonly protoWantPreloads: boolean;
  readonly protoWant304: boolean;
  readonly secWantTls: boolean;
  readonly secWantTestssl: boolean;
  readonly qualityWantSmoke: boolean;
  readonly qualityWantLinks: boolean;
  readonly qualityWantAnchors: boolean;
  readonly qualityWantExternalLinks: boolean;
  readonly qualityWantAxe: boolean;
  readonly qualityWantLychee: boolean;
}

export interface RuleExecutionPlan {
  readonly enabled: ReadonlySet<ProbeId>;
  readonly disabled: readonly ProbeId[];
  readonly devices: readonly DeviceMode[];
  readonly substages: RuleSubstageHints;
}

function isBroadProbeWildcard(rule: string): boolean {
  const r = rule.trim().toLowerCase();
  return (
    r === '*' || /^(?:proto|http|sec|perf|lighthouse|quality|load):\*$/.test(r)
  );
}

function anyRuleMatchesPrefix(
  rules: readonly string[],
  prefixes: readonly string[],
  ignoreBroadWildcard = false,
): boolean {
  return rules.some((raw) => {
    const r = raw.trim().toLowerCase();
    if (ignoreBroadWildcard && isBroadProbeWildcard(r)) return false;
    return prefixes.some((p) => {
      if (r.endsWith('*')) {
        const stem = r.slice(0, -1);
        return p.startsWith(stem) || stem.startsWith(p);
      }
      return r === p || r.startsWith(p);
    });
  });
}

function resolveNarrowedDevices(
  rules: readonly string[],
  active: ReadonlySet<ProbeId>,
  hasUnprefixed: boolean,
  explicitDevices: readonly DeviceMode[] | undefined,
  defaultDevices: readonly DeviceMode[],
): readonly DeviceMode[] {
  if (explicitDevices !== undefined || !active.has('perf') || hasUnprefixed) {
    return explicitDevices ?? defaultDevices;
  }
  const perfRules = rules.filter((r) => inferProbeFromRuleId(r) === 'perf');
  if (perfRules.length === 0) return defaultDevices;
  const explicitDevs = new Set<DeviceMode>();
  for (const pr of perfRules) {
    const d = extractDeviceFromRuleId(pr);
    if (d === null) return defaultDevices;
    explicitDevs.add(d);
  }
  return explicitDevs.size > 0 ? [...explicitDevs] : defaultDevices;
}

/** 在 `--rule` 生效时规划最小探针集合、设备档位与子阶段裁剪 */
export function planRuleExecution(input: {
  readonly rules: readonly string[];
  readonly explicitOnly?: readonly GateKind[];
  readonly explicitSkip?: readonly GateKind[];
  readonly explicitDevices?: readonly DeviceMode[];
  readonly defaultDevices: readonly DeviceMode[];
  readonly preset: AuditPreset;
  readonly config: RimConfig;
}): RuleExecutionPlan {
  const { rules, explicitOnly, explicitSkip, explicitDevices, defaultDevices } =
    input;
  const active = new Set<ProbeId>();
  let hasUnprefixed = false;
  let hasUniversalWildcard = false;

  for (const r of rules) {
    const lower = r.trim().toLowerCase();
    if (lower === '*') {
      hasUniversalWildcard = true;
      continue;
    }
    const inferred = inferProbeFromRuleId(r);
    if (inferred !== null) {
      active.add(inferred);
    } else if (KEBAB_AUDIT_RE.test(lower)) {
      hasUnprefixed = true;
    }
  }

  if (hasUniversalWildcard) {
    if (input.preset === 'quick') {
      active.add('proto');
      active.add('sec');
    } else if (input.preset === 'ci') {
      active.add('proto');
      active.add('sec');
      active.add('perf');
      if (
        input.config.quality?.enabled === true ||
        input.config.smoke?.enabled === true ||
        input.config.quality?.smoke?.enabled === true
      ) {
        active.add('quality');
      }
    } else {
      for (const p of ALL_PROBES) active.add(p);
    }
    if (
      input.config.proto?.enabled === false ||
      input.config.http?.enabled === false
    ) {
      active.delete('proto');
    }
    if (input.config.sec?.enabled === false) active.delete('sec');
    if (input.config.perf?.enabled === false) active.delete('perf');
    if (input.config.quality?.enabled === false) active.delete('quality');
    if (input.config.load?.enabled === false) active.delete('load');
  }

  if (hasUnprefixed) {
    if (explicitOnly !== undefined && explicitOnly.length > 0) {
      for (const k of explicitOnly) {
        for (const p of expandGateKind(k)) active.add(p);
      }
    } else {
      active.add('perf');
      if (
        input.preset === 'full' ||
        input.config.quality?.checkAxe === true ||
        input.config.quality?.enabled === true
      ) {
        active.add('quality');
      }
    }
  }

  if (explicitOnly !== undefined && explicitOnly.length > 0) {
    const allowed = new Set<ProbeId>();
    for (const k of explicitOnly) {
      for (const p of expandGateKind(k)) allowed.add(p);
    }
    for (const p of active) {
      if (!allowed.has(p)) active.delete(p);
    }
  }

  for (const k of explicitSkip ?? []) {
    for (const p of expandGateKind(k)) active.delete(p);
  }

  const devices = resolveNarrowedDevices(
    rules,
    active,
    hasUnprefixed || hasUniversalWildcard,
    explicitDevices,
    defaultDevices,
  );

  const substages: RuleSubstageHints = {
    protoWantH2H3:
      anyRuleMatchesPrefix(rules, ['proto:h2', 'proto:h3'], true) ||
      (anyRuleMatchesPrefix(rules, ['proto:h2', 'proto:h3']) &&
        (input.preset !== 'quick' || input.config.proto?.checkH2H3 === true)),
    protoWantPreloads: anyRuleMatchesPrefix(rules, [
      'proto:preload',
      'proto:critical',
      'proto:asset-immutable',
      'proto:*',
    ]),
    protoWant304: anyRuleMatchesPrefix(rules, [
      'proto:etag-304',
      'proto:validators-missing',
      'proto:*',
    ]),
    secWantTls:
      anyRuleMatchesPrefix(rules, ['sec:tls'], true) ||
      (anyRuleMatchesPrefix(rules, ['sec:tls']) &&
        (input.preset === 'full' || input.config.sec?.checkTls === true)),
    secWantTestssl:
      anyRuleMatchesPrefix(rules, ['sec:testssl'], true) ||
      (anyRuleMatchesPrefix(rules, ['sec:testssl']) &&
        input.config.sec?.runTestssl === true),
    qualityWantSmoke: anyRuleMatchesPrefix(rules, [
      'quality:smoke',
      'smoke',
      'quality:*',
    ]),
    qualityWantLinks: anyRuleMatchesPrefix(rules, [
      'quality:dead-links',
      'quality:links',
      'quality:redirect-chain',
      'quality:external-',
      'quality:*',
    ]),
    qualityWantAnchors: anyRuleMatchesPrefix(rules, [
      'quality:broken-anchors',
      'quality:anchors',
      'quality:*',
    ]),
    qualityWantExternalLinks:
      anyRuleMatchesPrefix(rules, ['quality:external-'], true) ||
      (anyRuleMatchesPrefix(rules, ['quality:external-']) &&
        (input.preset === 'full' ||
          input.config.quality?.checkExternalLinks === true)),
    qualityWantAxe:
      anyRuleMatchesPrefix(rules, ['quality:axe'], true) ||
      (hasUnprefixed && active.has('quality')) ||
      (anyRuleMatchesPrefix(rules, ['quality:axe']) &&
        (input.preset === 'full' || input.config.quality?.checkAxe === true)),
    qualityWantLychee:
      anyRuleMatchesPrefix(rules, ['quality:lychee'], true) ||
      (anyRuleMatchesPrefix(rules, ['quality:lychee']) &&
        input.config.quality?.runLychee === true),
  };

  const disabled = ALL_PROBES.filter((p) => !active.has(p));
  return { enabled: active, disabled, devices, substages };
}

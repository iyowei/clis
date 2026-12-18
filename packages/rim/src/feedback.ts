/**
 * AI 友好反馈增强器 (`feedback.ts`):
 * - 确定性归属分类 (`owner`: app-code | edge-config | infra-tls | third-party | test-env);
 * - 最小可复制单条靶向复测命令构造 (`repro`: `rim ... --only <probe> --rule <id>`);
 * - 统一附加到 `probes[].findings[]`、`verdict.*[]` 与 `lighthouse.summaries[].findings[]`。
 */
import { sanitizeLine } from './locale.ts';
import type {
  DeviceMode,
  FindingOwner,
  GateCheckItem,
  GateCheckStatus,
  GateKind,
  GateVerdict,
  LighthousePresetSummary,
  ProbeFinding,
  ProbeId,
  ProbeResult,
  ProbeStatus,
  RunningTarget,
  SiteProfile,
} from './types.ts';

const INFRA_TLS_EXACT: ReadonlySet<string> = new Set([
  'proto:h3-mtu-blackhole',
  'proto:h2-h3-failed',
  'proto:h3-negotiation',
  'proto:h2-h3-mtu',
]);

const EDGE_CONFIG_EXACT: ReadonlySet<string> = new Set([
  'sec:hsts',
  'sec:hsts-short',
  'proto:compression',
  'proto:compression-no-br',
  'proto:compression-none',
  'proto:encoding-required',
  'proto:vary-accept-encoding',
  'proto:etag-304',
  'proto:validators-missing',
  'proto:html-cache-immutable',
  'proto:html-cache-missing',
  'proto:asset-immutable',
  'proto:ttfb',
  'uses-text-compression',
  'uses-long-cache-ttl',
  'cache-insight',
  'server-response-time',
  'redirects-http',
]);

const HEADER_POLICY_EXACT: ReadonlySet<string> = new Set([
  'sec:x-content-type-options',
  'sec:x-frame-options',
  'sec:referrer-policy',
  'sec:coop',
  'sec:permissions-policy',
]);

const THIRD_PARTY_EXACT: ReadonlySet<string> = new Set([
  'quality:external-dead-links',
  'quality:external-links',
  'quality:lychee',
]);

const TEST_ENV_EXACT: ReadonlySet<string> = new Set([
  'proto:unreachable',
  'sec:unreachable',
  'load:requires-allow-load',
  'gate:zero-checks',
]);

const TEST_ENV_CODES: ReadonlySet<string> = new Set([
  'NO_CHECKS_EXECUTED',
  'RULE_NOT_MATCHED',
  'SKIP_IN_STRICT_MODE',
  'MISSING_CATEGORY_SCORE',
  'MISSING_LONG_TASKS_AUDIT',
  'MISSING_TBT_METRIC',
  'MISSING_CLS_METRIC',
  'LIGHTHOUSE_RUNTIME_ERROR',
  'LIGHTHOUSE_SKIPPED',
  'HTTP_SKIPPED',
  'SMOKE_SKIPPED',
]);

// 安全裸词白名单: 严禁包含 `&` / `?` 等 shell 控制符与通配符, 防止恶意目标 URL 污染可复制复测命令
const SAFE_SHELL_TOKEN_RE = /^[A-Za-z0-9_./:@=%-]+$/;
const DEVICE_IN_RULE_RE = /^(?:perf|lighthouse):(mobile|desktop):/i;
const WAIVED_LH_RE = /^lighthouse:(mobile|desktop):waived:(.+)$/i;

export interface FindingFeedbackContext {
  readonly targetUrl: string;
  readonly bridgeMode: RunningTarget['mode'];
  readonly isLocal: boolean;
  readonly strict: boolean;
  readonly siteProfile?: SiteProfile;
  readonly allowLoad?: boolean;
  readonly configPath?: string;
  readonly multiRoute?: boolean;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
}

/** 确定性判定发现项责任归属 (纯函数, 供 AI 分诊与外部验证器协议 v1 消费) */
export function classifyFindingOwner(input: {
  readonly id: string;
  readonly probe: ProbeId | GateKind;
  readonly isLocal?: boolean;
  readonly status?: ProbeStatus | GateCheckStatus;
  readonly code?: string;
}): FindingOwner {
  const normId = input.id.trim().toLowerCase();
  const normProbe = input.probe.trim().toLowerCase();
  const code = input.code?.trim().toUpperCase();

  if (
    TEST_ENV_EXACT.has(normId) ||
    normId.endsWith(':runtime') ||
    code === 'NO_CHECKS_EXECUTED'
  ) {
    return 'test-env';
  }

  if (
    INFRA_TLS_EXACT.has(normId) ||
    normId.startsWith('sec:tls') ||
    normId.startsWith('sec:testssl')
  ) {
    return 'infra-tls';
  }

  if (THIRD_PARTY_EXACT.has(normId) || normId.startsWith('third-party-')) {
    return 'third-party';
  }

  if (
    EDGE_CONFIG_EXACT.has(normId) ||
    normId.startsWith('sec:fingerprint-') ||
    normId.startsWith('sec:forbid-')
  ) {
    return 'edge-config';
  }

  if (
    HEADER_POLICY_EXACT.has(normId) ||
    normId.startsWith('sec:csp') ||
    normId.startsWith('sec:header:')
  ) {
    return input.isLocal === true ? 'app-code' : 'edge-config';
  }

  if (normProbe === 'load' || normId.startsWith('load:')) {
    return input.isLocal === true ? 'app-code' : 'edge-config';
  }

  if (
    input.status === 'SKIP' ||
    input.status === 'skip' ||
    (code !== undefined &&
      (TEST_ENV_CODES.has(code) || code.endsWith('_SKIPPED')))
  ) {
    return 'test-env';
  }

  return 'app-code';
}

function shellQuoteIfNeeded(raw: string): string {
  const clean = sanitizeLine(raw).trim();
  if (clean === '') return "''";
  if (SAFE_SHELL_TOKEN_RE.test(clean)) return clean;
  return `'${clean.replaceAll("'", "'\\''")}'`;
}

function normalizeGateToProbe(probe: ProbeId | GateKind): ProbeId {
  if (probe === 'lighthouse') return 'perf';
  if (probe === 'http') return 'proto';
  if (probe === 'smoke') return 'quality';
  return probe;
}

function extractDeviceFromId(id: string): DeviceMode | undefined {
  const match = DEVICE_IN_RULE_RE.exec(id);
  if (match === null) return undefined;
  const dev = match[1]!.toLowerCase();
  return dev === 'mobile' || dev === 'desktop' ? dev : undefined;
}

function normalizeRuleIdForRepro(id: string): string | null {
  const clean = sanitizeLine(id).trim();
  if (clean === '' || clean === 'gate:zero-checks') return null;
  const waivedMatch = WAIVED_LH_RE.exec(clean);
  if (waivedMatch !== null) return waivedMatch[2]!;
  return clean;
}

/** 构造最小可复制的单条靶向复测 CLI 命令 (纯函数) */
export function buildFindingReproCommand(input: {
  readonly id: string;
  readonly probe: ProbeId | GateKind;
  readonly targetUrl: string;
  readonly bridgeMode: RunningTarget['mode'];
  readonly route?: string;
  readonly device?: DeviceMode;
  readonly strict?: boolean;
  readonly siteProfile?: SiteProfile;
  readonly allowLoad?: boolean;
  readonly configPath?: string;
  readonly multiRoute?: boolean;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
}): string {
  const probe = normalizeGateToProbe(input.probe);
  const parts: string[] = ['rim'];

  if (input.bridgeMode === 'url') {
    parts.push(shellQuoteIfNeeded(input.targetUrl));
  } else {
    parts.push('--local');
    if (input.serveDir !== undefined && input.serveDir.trim() !== '') {
      parts.push('--serve-dir', shellQuoteIfNeeded(input.serveDir));
    } else if (
      input.bridgeModule !== undefined &&
      input.bridgeModule.trim() !== ''
    ) {
      parts.push('--bridge', shellQuoteIfNeeded(input.bridgeModule));
    } else if (
      input.startCommand !== undefined &&
      input.startCommand.trim() !== ''
    ) {
      parts.push('--start', shellQuoteIfNeeded(input.startCommand));
    }
  }

  if (input.configPath !== undefined && input.configPath.trim() !== '') {
    parts.push('--config', shellQuoteIfNeeded(input.configPath));
  }

  let urlPath = '/';
  try {
    urlPath = new URL(input.targetUrl).pathname || '/';
  } catch {
    urlPath = '/';
  }
  const route = input.route?.trim();
  const isProtoRouteRule = input.id
    .trim()
    .toLowerCase()
    .startsWith('proto:route:');
  if (
    !isProtoRouteRule &&
    route !== undefined &&
    route !== '' &&
    (route !== '/' || (input.multiRoute === true && probe === 'perf')) &&
    (input.bridgeMode !== 'url' || route !== urlPath)
  ) {
    parts.push('--path', shellQuoteIfNeeded(route));
  }

  parts.push('--only', probe);

  const device = input.device ?? extractDeviceFromId(input.id);
  if (probe === 'perf' && device !== undefined) {
    parts.push('--device', device);
  }
  if (
    probe === 'perf' &&
    input.siteProfile !== undefined &&
    input.siteProfile !== 'landing'
  ) {
    parts.push('--site-profile', input.siteProfile);
  }

  const ruleArg = normalizeRuleIdForRepro(input.id);
  if (ruleArg !== null) {
    parts.push('--rule', shellQuoteIfNeeded(ruleArg));
  }

  if (probe === 'load' && input.allowLoad === true) {
    parts.push('--allow-load');
  }

  if (input.strict === true) {
    parts.push('--strict');
  }

  return parts.join(' ');
}

function annotateFinding(
  finding: ProbeFinding,
  ctx: FindingFeedbackContext,
): ProbeFinding {
  const owner =
    finding.owner ??
    classifyFindingOwner({
      id: finding.id,
      probe: finding.probe,
      isLocal: ctx.isLocal,
      status: finding.status,
    });
  const repro =
    finding.repro ??
    buildFindingReproCommand({
      id: finding.id,
      probe: finding.probe,
      targetUrl: ctx.targetUrl,
      bridgeMode: ctx.bridgeMode,
      route: finding.route,
      device: finding.device,
      strict: ctx.strict,
      siteProfile: ctx.siteProfile,
      allowLoad: ctx.allowLoad,
      configPath: ctx.configPath,
      multiRoute: ctx.multiRoute,
      serveDir: ctx.serveDir,
      bridgeModule: ctx.bridgeModule,
      startCommand: ctx.startCommand,
    });
  return { ...finding, owner, repro };
}

/** 为全部探针的 findings 附加结构化 `owner` 与 `repro` 字段 */
export function annotateProbeResultsWithFeedback(
  probes: readonly ProbeResult[],
  ctx: FindingFeedbackContext,
): ProbeResult[] {
  return probes.map((probe) => ({
    ...probe,
    findings: probe.findings.map((f) => annotateFinding(f, ctx)),
  }));
}

/** 为 Lighthouse 子审计扣分项补充 `owner` 归属分类 */
export function annotateLighthouseSummariesWithOwner(
  summaries: readonly LighthousePresetSummary[],
  isLocal: boolean,
): LighthousePresetSummary[] {
  return summaries.map((s) => ({
    ...s,
    findings: s.findings.map((lf) => ({
      ...lf,
      owner:
        lf.owner ??
        classifyFindingOwner({
          id: lf.id,
          probe: 'perf',
          isLocal,
        }),
    })),
  }));
}

function extractRouteFromMessage(
  message: string,
  multiRoute: boolean | undefined,
): string | undefined {
  const m = /^(?:mobile|desktop)\(([^)]+)\)\s/.exec(message);
  if (m !== null) return m[1];
  if (multiRoute === true && /^(?:mobile|desktop)\s/.test(message)) {
    return '/';
  }
  return undefined;
}

function annotateCheckItem(
  item: GateCheckItem,
  ctx: FindingFeedbackContext,
): GateCheckItem {
  if (item.status === 'disabled') return item;
  const owner =
    item.owner ??
    classifyFindingOwner({
      id: item.id,
      probe: item.gate,
      isLocal: ctx.isLocal,
      status: item.status,
      code: item.code,
    });
  const repro =
    item.repro ??
    buildFindingReproCommand({
      id: item.id,
      probe: item.gate,
      targetUrl: ctx.targetUrl,
      bridgeMode: ctx.bridgeMode,
      route: extractRouteFromMessage(item.message, ctx.multiRoute),
      strict: ctx.strict,
      siteProfile: ctx.siteProfile,
      allowLoad: ctx.allowLoad,
      configPath: ctx.configPath,
      multiRoute: ctx.multiRoute,
      serveDir: ctx.serveDir,
      bridgeModule: ctx.bridgeModule,
      startCommand: ctx.startCommand,
    });
  return { ...item, owner, repro };
}

/** 为 `GateVerdict` 全部非禁用检查项附加结构化 `owner` 与 `repro` 字段 */
export function annotateVerdictWithFeedback(
  verdict: GateVerdict,
  ctx: FindingFeedbackContext,
): GateVerdict {
  return {
    ...verdict,
    checks: verdict.checks.map((c) => annotateCheckItem(c, ctx)),
    failures: verdict.failures.map((c) => annotateCheckItem(c, ctx)),
    warnings: verdict.warnings.map((c) => annotateCheckItem(c, ctx)),
    waived: verdict.waived.map((c) => annotateCheckItem(c, ctx)),
    skipped: verdict.skipped.map((c) => annotateCheckItem(c, ctx)),
  };
}
